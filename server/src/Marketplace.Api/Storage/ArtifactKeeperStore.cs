using System.Net;
using System.Net.Http.Headers;
using System.Security.Cryptography;
using System.Text.Json;
using Marketplace.Api.Configuration;
using Microsoft.Extensions.Options;

namespace Marketplace.Api.Storage;

/// <summary>
/// Artifact Keeper's generic repository. Uploads are <c>PUT /api/v1/repositories/{repo}/artifacts/{path}</c>
/// and are immutable (a repeat returns 409); downloads are <c>GET …/download/{path}</c>. The store logs in
/// with the service credential and refreshes the bearer token before it expires. Nothing is cached in the
/// process, so any number of API replicas can serve downloads. A network error or a
/// 502/503/504 is retried once; after that the caller gets a 503 saying the store is unavailable.
/// </summary>
public sealed class ArtifactKeeperStore(
    HttpClient httpClient,
    IOptions<ArtifactKeeperOptions> options,
    TimeProvider timeProvider,
    ILogger<ArtifactKeeperStore> logger) : IArtifactStore
{
    private static readonly TimeSpan TokenMargin = TimeSpan.FromSeconds(60);
    private static readonly TimeSpan RetryDelay = TimeSpan.FromSeconds(1);

    private readonly SemaphoreSlim _loginLock = new(1, 1);

    private string? _token;
    private DateTimeOffset _tokenExpiresAt = DateTimeOffset.MinValue;

    public async Task<StoredArtifact> PutAsync(string path, ReadOnlyMemory<byte> bytes, CancellationToken cancellationToken)
    {
        var full = FullPath(path);
        using var response = await SendAsync(
            () =>
            {
                var request = new HttpRequestMessage(HttpMethod.Put, $"api/v1/repositories/{options.Value.Repository}/artifacts/{full}");
                request.Content = new ReadOnlyMemoryContent(bytes);
                request.Content.Headers.ContentType = new MediaTypeHeaderValue("application/zip");
                return request;
            },
            cancellationToken);
        if (response.StatusCode == HttpStatusCode.Conflict)
        {
            throw new ArtifactConflictException(full);
        }

        if (!response.IsSuccessStatusCode)
        {
            throw Unavailable($"Artifact Keeper upload of {full} failed with HTTP {(int)response.StatusCode}.");
        }

        var expected = Convert.ToHexStringLower(SHA256.HashData(bytes.Span));
        await using var body = await response.Content.ReadAsStreamAsync(cancellationToken);
        using var document = await JsonDocument.ParseAsync(body, cancellationToken: cancellationToken);
        var reported = document.RootElement.TryGetProperty("checksum_sha256", out var checksum) ? checksum.GetString() : null;
        if (reported is not null && !string.Equals(reported, expected, StringComparison.OrdinalIgnoreCase))
        {
            throw new InvalidOperationException($"Artifact Keeper stored {full} with digest {reported}, expected {expected}.");
        }

        return new StoredArtifact(full, expected, bytes.Length);
    }

    public async Task<byte[]> GetAsync(string path, CancellationToken cancellationToken)
    {
        await using var stream = await OpenReadAsync(path, cancellationToken);
        using var buffer = new MemoryStream();
        await stream.CopyToAsync(buffer, cancellationToken);
        return buffer.ToArray();
    }

    public async Task<Stream> OpenReadAsync(string path, CancellationToken cancellationToken)
    {
        var full = FullPath(path);
        var response = await SendAsync(
            () => new HttpRequestMessage(HttpMethod.Get, $"api/v1/repositories/{options.Value.Repository}/download/{full}"),
            cancellationToken);
        if (response.StatusCode == HttpStatusCode.NotFound)
        {
            response.Dispose();
            throw new InvalidOperationException($"Artifact Keeper has no {full}, though the database lists it.");
        }

        if (!response.IsSuccessStatusCode)
        {
            response.Dispose();
            throw Unavailable($"Artifact Keeper download of {full} failed with HTTP {(int)response.StatusCode}.");
        }

        return new ResponseStream(response, await response.Content.ReadAsStreamAsync(cancellationToken));
    }

    public async Task DeleteAsync(string path, CancellationToken cancellationToken)
    {
        var full = FullPath(path);
        using var response = await SendAsync(
            () => new HttpRequestMessage(HttpMethod.Delete, $"api/v1/repositories/{options.Value.Repository}/artifacts/{full}"),
            cancellationToken);
        if (!response.IsSuccessStatusCode && response.StatusCode != HttpStatusCode.NotFound)
        {
            logger.LogError("Artifact Keeper refused to delete {Path} with HTTP {Status}.", full, (int)response.StatusCode);
            throw new ProblemException(502, $"The package store refused to delete {full} (HTTP {(int)response.StatusCode}). Try again, or delete it in Artifact Keeper.");
        }
    }

    public async Task<bool> CheckAsync(CancellationToken cancellationToken)
    {
        try
        {
            // Reuses the cached token: a login per probe used up Artifact Keeper's login rate limit,
            // and the 429s then reached publishes and downloads whose token had expired.
            using var response = await SendAsync(
                () => new HttpRequestMessage(HttpMethod.Get, $"api/v1/repositories/{options.Value.Repository}"),
                cancellationToken);
            if (!response.IsSuccessStatusCode)
            {
                logger.LogWarning("Artifact Keeper health check answered HTTP {Status}.", (int)response.StatusCode);
            }

            return response.IsSuccessStatusCode;
        }
        catch (Exception error) when (error is HttpRequestException or ProblemException or TaskCanceledException or JsonException or InvalidOperationException)
        {
            logger.LogWarning(error, "Artifact Keeper health check failed.");
            return false;
        }
    }

    private string FullPath(string path)
    {
        if (path.Length == 0 || path.StartsWith('/') || path.Contains("..", StringComparison.Ordinal) || path.Contains('\\'))
        {
            throw new ArgumentException($"Unsafe artifact path: {path}", nameof(path));
        }

        var prefix = options.Value.Prefix.Trim('/');
        return prefix.Length == 0 ? path : $"{prefix}/{path}";
    }

    private async Task<HttpResponseMessage> SendAsync(Func<HttpRequestMessage> build, CancellationToken cancellationToken)
    {
        var refresh = false;
        var reauthenticated = false;
        var retried = false;
        while (true)
        {
            HttpResponseMessage response;
            try
            {
                var token = await TokenAsync(refresh, cancellationToken);
                refresh = false;
                var request = build();
                request.Headers.Authorization = new AuthenticationHeaderValue("Bearer", token);
                response = await httpClient.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, cancellationToken);
            }
            catch (Exception error) when (error is HttpRequestException || (error is TaskCanceledException && !cancellationToken.IsCancellationRequested))
            {
                if (retried)
                {
                    throw Unavailable($"Artifact Keeper is unreachable: {error.Message}");
                }

                retried = true;
                logger.LogWarning(error, "Artifact Keeper request failed; retrying once.");
                await Task.Delay(RetryDelay, timeProvider, cancellationToken);
                continue;
            }

            if (response.StatusCode == HttpStatusCode.Unauthorized && !reauthenticated)
            {
                logger.LogWarning("Artifact Keeper rejected the bearer token; logging in again.");
                response.Dispose();
                reauthenticated = refresh = true;
                continue;
            }

            if (!retried && response.StatusCode is HttpStatusCode.BadGateway or HttpStatusCode.ServiceUnavailable or HttpStatusCode.GatewayTimeout)
            {
                logger.LogWarning("Artifact Keeper answered HTTP {Status}; retrying once.", (int)response.StatusCode);
                response.Dispose();
                retried = true;
                await Task.Delay(RetryDelay, timeProvider, cancellationToken);
                continue;
            }

            return response;
        }
    }

    /// <summary>Logs what went wrong and gives the caller a sentence they can act on.</summary>
    private ProblemException Unavailable(string detail)
    {
        logger.LogError("{Detail}", detail);
        return new ProblemException(503, "The package store is unavailable. Try again in a few minutes; if it keeps failing, tell the marketplace admins.");
    }

    private async Task<string> TokenAsync(bool forceRefresh, CancellationToken cancellationToken)
    {
        var now = timeProvider.GetUtcNow();
        if (!forceRefresh && _token is not null && now < _tokenExpiresAt)
        {
            return _token;
        }

        await _loginLock.WaitAsync(cancellationToken);
        try
        {
            now = timeProvider.GetUtcNow();
            if (!forceRefresh && _token is not null && now < _tokenExpiresAt)
            {
                return _token;
            }

            using var response = await httpClient.PostAsJsonAsync(
                "api/v1/auth/login",
                new { username = options.Value.Username, password = options.Value.Password },
                cancellationToken);
            if (response.StatusCode is HttpStatusCode.BadGateway or HttpStatusCode.ServiceUnavailable or HttpStatusCode.GatewayTimeout)
            {
                // Transient: SendAsync retries it once like any other request.
                throw new HttpRequestException($"Artifact Keeper login answered HTTP {(int)response.StatusCode}.", null, response.StatusCode);
            }

            if (!response.IsSuccessStatusCode)
            {
                throw Unavailable($"Artifact Keeper login failed with HTTP {(int)response.StatusCode}.");
            }

            await using var body = await response.Content.ReadAsStreamAsync(cancellationToken);
            using var document = await JsonDocument.ParseAsync(body, cancellationToken: cancellationToken);
            var token = document.RootElement.GetProperty("access_token").GetString()
                ?? throw new InvalidOperationException("Artifact Keeper login returned no access token.");
            _token = token;
            _tokenExpiresAt = ExpiryOf(token, now) - TokenMargin;
            return token;
        }
        finally
        {
            _loginLock.Release();
        }
    }

    /// <summary>Reads <c>exp</c> from the JWT payload; falls back to 20 minutes when absent.</summary>
    internal static DateTimeOffset ExpiryOf(string token, DateTimeOffset now)
    {
        var parts = token.Split('.');
        if (parts.Length < 2)
        {
            return now.AddMinutes(20);
        }

        try
        {
            var payload = parts[1].Replace('-', '+').Replace('_', '/');
            payload = payload.PadRight(payload.Length + (4 - payload.Length % 4) % 4, '=');
            using var document = JsonDocument.Parse(Convert.FromBase64String(payload));
            return document.RootElement.TryGetProperty("exp", out var exp) && exp.TryGetInt64(out var seconds)
                ? DateTimeOffset.FromUnixTimeSeconds(seconds)
                : now.AddMinutes(20);
        }
        catch (FormatException)
        {
            return now.AddMinutes(20);
        }
        catch (JsonException)
        {
            return now.AddMinutes(20);
        }
    }

    /// <summary>The download body, which owns its response so the connection returns to the pool when it is read.</summary>
    private sealed class ResponseStream(HttpResponseMessage response, Stream inner) : Stream
    {
        public override bool CanRead => true;

        public override bool CanSeek => false;

        public override bool CanWrite => false;

        public override long Length => response.Content.Headers.ContentLength ?? throw new NotSupportedException();

        public override long Position { get => throw new NotSupportedException(); set => throw new NotSupportedException(); }

        public override int Read(byte[] buffer, int offset, int count) => inner.Read(buffer, offset, count);

        public override ValueTask<int> ReadAsync(Memory<byte> buffer, CancellationToken cancellationToken = default) => inner.ReadAsync(buffer, cancellationToken);

        public override Task<int> ReadAsync(byte[] buffer, int offset, int count, CancellationToken cancellationToken) => inner.ReadAsync(buffer, offset, count, cancellationToken);

        public override void Flush()
        {
        }

        public override long Seek(long offset, SeekOrigin origin) => throw new NotSupportedException();

        public override void SetLength(long value) => throw new NotSupportedException();

        public override void Write(byte[] buffer, int offset, int count) => throw new NotSupportedException();

        protected override void Dispose(bool disposing)
        {
            if (disposing)
            {
                inner.Dispose();
                response.Dispose();
            }

            base.Dispose(disposing);
        }
    }
}
