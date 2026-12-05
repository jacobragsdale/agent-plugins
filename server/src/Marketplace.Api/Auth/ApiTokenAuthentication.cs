using System.Buffers.Text;
using System.Globalization;
using System.Security.Claims;
using System.Security.Cryptography;
using System.Text;
using System.Text.Encodings.Web;
using Marketplace.Api.Data;
using Microsoft.AspNetCore.Authentication;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.Options;

namespace Marketplace.Api.Auth;

/// <summary>
/// Signs in <c>Authorization: Bearer ap_pub_…</c> and <c>ap_read_…</c> tokens a team owner created. Only the
/// token's SHA-256 is stored; a revoked or expired token is refused with a sentence a pipeline log can show.
/// </summary>
public sealed class ApiTokenAuthentication(
    IOptionsMonitor<AuthenticationSchemeOptions> options,
    ILoggerFactory logger,
    UrlEncoder encoder,
    MarketplaceDbContext db,
    TimeProvider timeProvider) : AuthenticationHandler<AuthenticationSchemeOptions>(options, logger, encoder)
{
    public const string SchemeName = "ApiToken";

    /// <summary>Marks a principal a scoped token signed in. Its value is the token's id.</summary>
    public const string TokenClaim = "marketplace:token";

    public const string PublishPrefix = "ap_pub_";
    public const string ReadPrefix = "ap_read_";

    /// <summary>Whether the request carries a marketplace token rather than an OIDC JWT.</summary>
    public static bool Carries(HttpContext context)
    {
        var header = context.Request.Headers.Authorization.ToString();
        return header.StartsWith("Bearer " + PublishPrefix, StringComparison.Ordinal) || header.StartsWith("Bearer " + ReadPrefix, StringComparison.Ordinal);
    }

    public static string Hash(string token) => Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes(token)));

    protected override async Task<AuthenticateResult> HandleAuthenticateAsync()
    {
        if (!Carries(Context))
        {
            return AuthenticateResult.NoResult();
        }

        var secret = Request.Headers.Authorization.ToString()["Bearer ".Length..].Trim();
        var hash = Hash(secret);
        var token = await db.ApiTokens.SingleOrDefaultAsync(candidate => candidate.Hash == hash, Context.RequestAborted);
        var now = timeProvider.GetUtcNow().UtcDateTime;
        if (token is null)
        {
            return AuthenticateResult.Fail("The marketplace does not know this token. Ask a team owner for a new one.");
        }

        if (token.RevokedAt is not null)
        {
            return AuthenticateResult.Fail($"The token {token.Prefix} was revoked. Ask a team owner for a new one.");
        }

        if (token.ExpiresAt is { } expires && expires <= now)
        {
            return AuthenticateResult.Fail($"The token {token.Prefix} expired on {expires:yyyy-MM-dd}. Ask a team owner for a new one.");
        }

        if (token.LastUsedAt is null || now - token.LastUsedAt > TimeSpan.FromHours(1))
        {
            token.LastUsedAt = now;
            await db.SaveChangesAsync(Context.RequestAborted);
        }

        db.Entry(token).State = EntityState.Detached;
        var identity = new ClaimsIdentity(SchemeName, ClaimTypes.Name, ClaimTypes.Role);
        identity.AddClaim(new Claim(ClaimTypes.Name, $"token:{token.Name} ({token.Prefix})"));
        identity.AddClaim(new Claim(TokenClaim, token.Id.ToString(CultureInfo.InvariantCulture)));
        return AuthenticateResult.Success(new AuthenticationTicket(new ClaimsPrincipal(identity), SchemeName));
    }

    protected override async Task HandleChallengeAsync(AuthenticationProperties properties)
    {
        var result = await HandleAuthenticateOnceSafeAsync();
        Response.StatusCode = StatusCodes.Status401Unauthorized;
        Response.Headers.WWWAuthenticate = "Bearer";
        await Context.RequestServices.GetRequiredService<IProblemDetailsService>().WriteAsync(new ProblemDetailsContext
        {
            HttpContext = Context,
            ProblemDetails = new Microsoft.AspNetCore.Mvc.ProblemDetails { Status = 401, Title = "The marketplace did not accept this token.", Detail = result.Failure?.Message },
        });
    }
}

public sealed record CreateTokenRequest(string? Namespace, string? Scope, string? Bundle, string? Name, DateTime? ExpiresAt);

/// <summary>A token without its secret. <see cref="Scope"/> is <c>publish</c> or <c>read</c>.</summary>
public sealed record TokenView(int Id, string Name, string Prefix, string Scope, string Namespace, string? Bundle, string CreatedBy, DateTime CreatedAt, DateTime? ExpiresAt, DateTime? RevokedAt, DateTime? LastUsedAt);

/// <summary>A new token: <see cref="Token"/> is the secret, shown this once.</summary>
public sealed record CreatedToken(int Id, string Token, string Name, string Prefix, string Scope, string Namespace, string? Bundle, DateTime? ExpiresAt);

/// <summary>Team owners create, list, and revoke their team's scoped tokens.</summary>
public sealed class TokenService(MarketplaceDbContext db, TimeProvider timeProvider)
{
    public const int MaxName = 64;

    public async Task<CreatedToken> CreateAsync(MarketplaceIdentity identity, CreateTokenRequest request, CancellationToken cancellationToken)
    {
        var ns = request.Namespace?.Trim() ?? string.Empty;
        await OwnedTeamAsync(identity, ns, cancellationToken);
        var scope = request.Scope?.Trim().ToLowerInvariant() switch
        {
            "publish" => TokenScope.Publish,
            "read" => TokenScope.Read,
            var other => throw new ProblemException(422, $"A token's scope is publish or read, not {other ?? "nothing"}."),
        };
        var name = request.Name?.Trim() ?? string.Empty;
        if (name.Length is 0 or > MaxName)
        {
            throw new ProblemException(422, $"Name the token (up to {MaxName} characters), for example after the pipeline that uses it.");
        }

        var now = timeProvider.GetUtcNow().UtcDateTime;
        if (request.ExpiresAt is { } expires && expires.ToUniversalTime() <= now)
        {
            throw new ProblemException(422, "A token's expiry must be in the future.");
        }

        string? bundleNs = null;
        string? bundleId = null;
        if (request.Bundle is { Length: > 0 } bundle)
        {
            if (scope != TokenScope.Read)
            {
                throw new ProblemException(422, "Only a read token can be narrowed to one bundle.");
            }

            var slash = bundle.IndexOf('/');
            (bundleNs, bundleId) = slash > 0 ? (bundle[..slash], bundle[(slash + 1)..]) : (ns, bundle);
            if (bundleNs != ns || !await db.Bundles.AnyAsync(candidate => candidate.Namespace == bundleNs && candidate.BundleId == bundleId, cancellationToken))
            {
                throw new ProblemException(422, $"{ns} has no bundle {bundle}. A read token can be narrowed to one of the team's own bundles.");
            }
        }

        var prefix = scope == TokenScope.Publish ? ApiTokenAuthentication.PublishPrefix : ApiTokenAuthentication.ReadPrefix;
        var secret = prefix + Base64Url.EncodeToString(RandomNumberGenerator.GetBytes(32));
        var token = new ApiToken
        {
            Name = name,
            Prefix = secret[..(prefix.Length + 4)],
            Hash = ApiTokenAuthentication.Hash(secret),
            Scope = scope,
            Namespace = ns,
            BundleNamespace = bundleNs,
            BundleId = bundleId,
            CreatedByUserId = identity.UserId!.Value,
            CreatedAt = now,
            ExpiresAt = request.ExpiresAt?.ToUniversalTime(),
        };
        db.ApiTokens.Add(token);
        db.Audit(identity.Account, "token.create", ns, $"{token.Prefix} {name} ({scope.ToString().ToLowerInvariant()})", now);
        await db.SaveChangesAsync(cancellationToken);
        return new CreatedToken(token.Id, secret, name, token.Prefix, Scope(scope), ns, Bundle(token), token.ExpiresAt);
    }

    public async Task<TokenView[]> ListAsync(MarketplaceIdentity identity, string? ns, CancellationToken cancellationToken)
    {
        var namespaces = ns is { Length: > 0 } one
            ? [(await OwnedTeamAsync(identity, one, cancellationToken)).Namespace]
            : identity.Teams.Where(team => team.Owner).Select(team => team.Namespace).ToArray();
        var tokens = await db.ApiTokens.AsNoTracking().Include(token => token.CreatedBy)
            .Where(token => namespaces.Contains(token.Namespace))
            .OrderBy(token => token.Namespace).ThenByDescending(token => token.CreatedAt)
            .ToListAsync(cancellationToken);
        return tokens.Select(token => new TokenView(token.Id, token.Name, token.Prefix, Scope(token.Scope), token.Namespace, Bundle(token), token.CreatedBy.Account, token.CreatedAt, token.ExpiresAt, token.RevokedAt, token.LastUsedAt)).ToArray();
    }

    public async Task RevokeAsync(MarketplaceIdentity identity, int id, CancellationToken cancellationToken)
    {
        var token = await db.ApiTokens.FindAsync([id], cancellationToken);
        if (token is null || !identity.IsTeamOwner(token.Namespace))
        {
            throw ProblemException.NotFound($"Token {id}");
        }

        if (token.RevokedAt is null)
        {
            token.RevokedAt = timeProvider.GetUtcNow().UtcDateTime;
            db.Audit(identity.Account, "token.revoke", token.Namespace, $"{token.Prefix} {token.Name}", token.RevokedAt.Value);
            await db.SaveChangesAsync(cancellationToken);
        }
    }

    private async Task<Publisher> OwnedTeamAsync(MarketplaceIdentity identity, string ns, CancellationToken cancellationToken)
    {
        if (identity.UserId is null)
        {
            throw new ProblemException(403, "Only a person can manage tokens.");
        }

        var team = await db.Publishers.AsNoTracking().SingleOrDefaultAsync(publisher => publisher.Namespace == ns && publisher.Kind == PublisherKind.Team, cancellationToken);
        if (team is null || !(identity.InTeam(ns) || identity.IsAdmin))
        {
            throw ProblemException.NotFound($"The team {ns}");
        }

        return identity.IsTeamOwner(ns) ? team : throw new ProblemException(403, $"Only the owners of {team.DisplayName} manage its tokens.");
    }

    private static string Scope(TokenScope scope) => scope == TokenScope.Publish ? "publish" : "read";

    private static string? Bundle(ApiToken token) => token.BundleNamespace is { } ns ? $"{ns}/{token.BundleId}" : null;
}
