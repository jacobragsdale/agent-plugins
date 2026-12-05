using System.Security.Cryptography;
using Marketplace.Api.Storage;
using Microsoft.AspNetCore.Authentication.JwtBearer;
using Microsoft.AspNetCore.Hosting;
using Microsoft.AspNetCore.Mvc.Testing;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.DependencyInjection.Extensions;
using Microsoft.IdentityModel.JsonWebTokens;
using Microsoft.IdentityModel.Protocols;
using Microsoft.IdentityModel.Protocols.OpenIdConnect;
using Microsoft.IdentityModel.Tokens;
using Npgsql;
using Testcontainers.PostgreSql;
using Xunit;

namespace Marketplace.Api.Tests;

/// <summary>
/// Hosts the API in Development mode against a throwaway PostgreSQL container, with an in-memory
/// artifact store. The validator is the real Rust binary that <c>MARKETPLACE_VALIDATOR</c> names (or the
/// debug build): the server has one validator, so the suite tests it rather than a stand-in.
/// </summary>
public sealed class MarketplaceApiFactory : WebApplicationFactory<Program>, IAsyncLifetime
{
    private readonly PostgreSqlContainer _postgres = new PostgreSqlBuilder("postgres:16-alpine")
        .WithDatabase("marketplace")
        .WithUsername("marketplace")
        .WithPassword("marketplace")
        .Build();

    /// <summary>A CI issuer shaped like GitHub Actions: the account is <c>github:</c> plus the repository.</summary>
    public const string GitHubIssuer = "https://ci.test";

    /// <summary>A CI issuer shaped like Entra ID: the account is <c>app:</c> plus the service principal's object ID.</summary>
    public const string EntraIssuer = "https://login.test/tenant/v2.0";

    public const string MachineAudience = "https://marketplace.test";

    /// <summary>Signs the machine tokens both test issuers publish, so no discovery document is fetched.</summary>
    private static readonly SymmetricSecurityKey SigningKey = new(RandomNumberGenerator.GetBytes(32));

    public InMemoryArtifactStore Store { get; } = new();

    public string ValidatorPath { get; } = LocateValidator()
        ?? throw new InvalidOperationException("The tests need the Rust validator: build it with cargo build --bin validate-source, or set MARKETPLACE_VALIDATOR.");

    /// <summary>Stands in for the Angular build and the installer folder.</summary>
    public string SiteRoot { get; } = Directory.CreateTempSubdirectory("marketplace-site-").FullName;

    public async ValueTask InitializeAsync() => await _postgres.StartAsync();

    /// <summary>A second, empty database on the same server, for tests that drive migrations themselves.</summary>
    public async Task<string> CreateDatabaseAsync(string name)
    {
        await using var connection = new NpgsqlConnection(_postgres.GetConnectionString());
        await connection.OpenAsync();
        await using var command = new NpgsqlCommand($"CREATE DATABASE \"{name}\"", connection);
        await command.ExecuteNonQueryAsync();
        return new NpgsqlConnectionStringBuilder(_postgres.GetConnectionString()) { Database = name }.ConnectionString;
    }

    public override async ValueTask DisposeAsync()
    {
        await base.DisposeAsync();
        await _postgres.DisposeAsync();
        Directory.Delete(SiteRoot, recursive: true);
    }

    protected override void ConfigureWebHost(IWebHostBuilder builder)
    {
        builder.UseEnvironment("Development");
        var webRoot = Directory.CreateDirectory(Path.Combine(SiteRoot, "wwwroot")).FullName;
        File.WriteAllText(Path.Combine(webRoot, "index.html"), "<!doctype html><title>Agent Plugins</title>");
        var downloads = Directory.CreateDirectory(Path.Combine(SiteRoot, "downloads", "releases", "0.1.0")).Parent!.Parent!.FullName;
        File.WriteAllText(Path.Combine(downloads, "manifest.json"), "{}");
        File.WriteAllText(Path.Combine(downloads, "releases", "0.1.0", "Agent-Plugins.AppImage"), "binary");
        builder.UseWebRoot(webRoot);
        builder.UseSetting("Server:DownloadsPath", downloads);
        builder.UseSetting("ConnectionStrings:Marketplace", _postgres.GetConnectionString());
        builder.UseSetting("Server:PublicBaseUrl", "https://marketplace.test");
        builder.UseSetting("Auth:EnableNegotiate", "false");
        builder.UseSetting("Auth:AdminAccounts:0", "TEST\\admin");
        builder.UseSetting("Auth:OfficialPublishers:0", "TEST\\curator");
        // A machine named like an admin is still no admin.
        builder.UseSetting("Auth:AdminAccounts:1", "github:acme/admin");
        builder.UseSetting("Auth:Machines:0:Authority", GitHubIssuer);
        builder.UseSetting("Auth:Machines:0:Audience", MachineAudience);
        builder.UseSetting("Auth:Machines:0:AccountClaim", "repository");
        builder.UseSetting("Auth:Machines:0:Prefix", "github:");
        builder.UseSetting("Auth:Machines:1:Authority", EntraIssuer);
        builder.UseSetting("Auth:Machines:1:Audience", "api://marketplace");
        builder.UseSetting("Auth:Machines:1:AccountClaim", "oid");
        builder.UseSetting("Auth:Machines:1:Prefix", "app:");
        builder.UseSetting("Client:MinimumVersion", "2.0.0");
        builder.UseSetting("Client:LatestVersion", "2.0.1");
        builder.UseSetting("Mcp:AllowedRemoteDomains:0", "*.contoso.internal");
        builder.UseSetting("RateLimits:WritesPerMinute", "100000");
        builder.UseSetting("RateLimits:UploadsPerHour", "100000");
        builder.UseSetting("Validator:Path", ValidatorPath);

        builder.ConfigureServices(services =>
        {
            foreach (var (scheme, issuer) in new[] { ("Machine0", GitHubIssuer), ("Machine1", EntraIssuer) })
            {
                services.PostConfigure<JwtBearerOptions>(scheme, options =>
                {
                    var configuration = new OpenIdConnectConfiguration { Issuer = issuer };
                    configuration.SigningKeys.Add(SigningKey);
                    options.ConfigurationManager = new StaticConfigurationManager<OpenIdConnectConfiguration>(configuration);
                });
            }

            services.RemoveAll<IArtifactStore>();
            services.AddSingleton<IArtifactStore>(Store);
        });
    }

    public HttpClient ClientFor(string account, params string[] groups)
    {
        var client = CreateClient();
        client.DefaultRequestHeaders.Add("X-Dev-User", account);
        if (groups.Length > 0)
        {
            client.DefaultRequestHeaders.Add("X-Dev-Groups", string.Join(',', groups));
        }

        return client;
    }

    /// <summary>A client that signs in with a scoped <c>ap_pub_</c> or <c>ap_read_</c> token.</summary>
    public HttpClient ClientForToken(string token)
    {
        var client = CreateClient();
        client.DefaultRequestHeaders.Authorization = new System.Net.Http.Headers.AuthenticationHeaderValue("Bearer", token);
        return client;
    }

    /// <summary>A client signed in as a CI pipeline, with a token from <paramref name="issuer"/> carrying <paramref name="claims"/>.</summary>
    public HttpClient ClientForMachine(IReadOnlyDictionary<string, object> claims, string issuer = GitHubIssuer, string audience = MachineAudience, DateTime? expires = null)
    {
        var client = CreateClient();
        client.DefaultRequestHeaders.Authorization = new System.Net.Http.Headers.AuthenticationHeaderValue("Bearer", MachineToken(claims, issuer, audience, expires));
        return client;
    }

    public static string MachineToken(IReadOnlyDictionary<string, object> claims, string issuer = GitHubIssuer, string audience = MachineAudience, DateTime? expires = null)
    {
        var until = expires ?? DateTime.UtcNow.AddMinutes(10);
        return new JsonWebTokenHandler().CreateToken(new SecurityTokenDescriptor
        {
            Issuer = issuer,
            Audience = audience,
            Claims = claims.ToDictionary(),
            NotBefore = until.AddMinutes(-20),
            IssuedAt = until.AddMinutes(-20),
            Expires = until,
            SigningCredentials = new SigningCredentials(SigningKey, SecurityAlgorithms.HmacSha256),
        });
    }

    private static string? LocateValidator()
    {
        var configured = Environment.GetEnvironmentVariable("MARKETPLACE_VALIDATOR");
        if (!string.IsNullOrEmpty(configured) && File.Exists(configured))
        {
            return configured;
        }

        var directory = AppContext.BaseDirectory;
        for (var depth = 0; depth < 8 && directory is not null; depth++)
        {
            var candidate = Path.Combine(directory, "src-tauri", "target", "debug", OperatingSystem.IsWindows() ? "validate-source.exe" : "validate-source");
            if (File.Exists(candidate))
            {
                return candidate;
            }

            directory = Path.GetDirectoryName(directory);
        }

        return null;
    }
}

public sealed class InMemoryArtifactStore : IArtifactStore
{
    private readonly Dictionary<string, byte[]> _blobs = new(StringComparer.Ordinal);
    private readonly HashSet<string> _cancelableDeletes = new(StringComparer.Ordinal);
    private readonly HashSet<string> _deleted = new(StringComparer.Ordinal);
    private readonly Lock _lock = new();

    public IReadOnlyCollection<string> Paths
    {
        get
        {
            lock (_lock)
            {
                return _blobs.Keys.ToArray();
            }
        }
    }

    public Task<StoredArtifact> PutAsync(string path, ReadOnlyMemory<byte> bytes, CancellationToken cancellationToken)
    {
        lock (_lock)
        {
            // Like Artifact Keeper, a deleted artifact keeps its path reserved.
            if (_deleted.Contains(path) || !_blobs.TryAdd(path, bytes.ToArray()))
            {
                throw new ArtifactConflictException(path);
            }
        }

        // Artifact Keeper answers with its full path, prefix included, which callers must not store as theirs.
        return Task.FromResult(new StoredArtifact($"prefix/{path}", Convert.ToHexStringLower(SHA256.HashData(bytes.Span)), bytes.Length));
    }

    public Task DeleteAsync(string path, CancellationToken cancellationToken)
    {
        lock (_lock)
        {
            if (_blobs.Remove(path))
            {
                _deleted.Add(path);
            }

            if (cancellationToken.CanBeCanceled)
            {
                _cancelableDeletes.Add(path);
            }
        }

        return Task.CompletedTask;
    }

    /// <summary>Whether <paramref name="path"/> was deleted with a token a hung-up request could cancel.</summary>
    public bool DeletedCancelably(string path)
    {
        lock (_lock)
        {
            return _cancelableDeletes.Contains(path);
        }
    }

    public Task<bool> CheckAsync(CancellationToken cancellationToken) => Task.FromResult(true);

    public Task<byte[]> GetAsync(string path, CancellationToken cancellationToken)
    {
        lock (_lock)
        {
            Reads++;
            return _blobs.TryGetValue(path, out var bytes)
                ? Task.FromResult(bytes)
                : throw new InvalidOperationException($"No artifact at {path}.");
        }
    }

    public async Task<Stream> OpenReadAsync(string path, CancellationToken cancellationToken) =>
        new MemoryStream(await GetAsync(path, cancellationToken), writable: false);

    /// <summary>How many times anything read a stored archive, to show a 304 never touches the store.</summary>
    public int Reads { get; private set; }
}
