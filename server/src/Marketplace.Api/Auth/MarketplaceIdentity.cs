using System.Security.Claims;
using System.Security.Cryptography;
using System.Text;
using System.Text.RegularExpressions;
using Marketplace.Api.Configuration;
using Marketplace.Api.Data;

namespace Marketplace.Api.Auth;

/// <summary>A team the caller belongs to, directly or through a group binding, with their highest role there.</summary>
public sealed record TeamMembership(string Namespace, string DisplayName, TeamRole Role)
{
    public bool Owner => Role == TeamRole.Owner;
}

/// <summary>The scoped token a caller signed in with: its target namespace and, for a read token, optionally one bundle.</summary>
public sealed record TokenAccess(int Id, string Name, TokenScope Scope, string Namespace, string? Bundle);

/// <summary>
/// The caller as the marketplace sees it, settled once per request by <see cref="UserDirectory"/>. A person has a
/// <see cref="UserId"/>; a CI pipeline (OIDC) or a scoped token has none and is <see cref="IsMachine"/>.
/// </summary>
public sealed record MarketplaceIdentity(
    string Account,
    string Namespace,
    string DisplayName,
    bool IsAdmin,
    IReadOnlyList<string> Namespaces,
    IReadOnlyList<string> Groups)
{
    public const string OfficialNamespace = "official";

    public int? UserId { get; init; }

    public IReadOnlyList<TeamMembership> Teams { get; init; } = [];

    /// <summary>An admin blocked the person: they may read, but not change anything.</summary>
    public bool IsBlocked { get; init; }

    /// <summary>A CI pipeline or a scoped token: never an admin, no personal namespace.</summary>
    public bool IsMachine { get; init; }

    public TokenAccess? Token { get; init; }

    /// <summary>May publish and manage content in <paramref name="ns"/>: their own namespace, a team they publish to, or anything for an admin.</summary>
    public bool Owns(string ns) => IsAdmin || Namespaces.Contains(ns, StringComparer.Ordinal);

    /// <summary>A member of the team in any role, so its private items are theirs to see and install.</summary>
    public bool InTeam(string ns) => Teams.Any(team => team.Namespace == ns);

    /// <summary>Sees everything in <paramref name="ns"/>, every version included.</summary>
    public bool Insider(string ns) => Owns(ns) || InTeam(ns);

    /// <summary>Owners manage a team's members, groups, tokens, starter kit, visibility, and destructive actions; admins may too.</summary>
    public bool IsTeamOwner(string ns) => IsAdmin || Teams.Any(team => team.Namespace == ns && team.Owner);

    /// <summary>AD group names are case-insensitive, so every group comparison is.</summary>
    public bool InGroup(string group) => Groups.Contains(group, StringComparer.OrdinalIgnoreCase);

    /// <summary>Who telemetry counts, without naming them.</summary>
    public string Subject => UserId is { } id ? $"user:{id}"
        : Token is { } token ? $"token:{token.Id}"
        : "machine:" + Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes(Account.ToLowerInvariant())))[..16];
}

public static partial class IdentityResolver
{
    /// <summary>Whether the principal is an admin by configuration, before any database lookup.</summary>
    public static bool IsAdmin(ClaimsPrincipal principal, AuthOptions options)
    {
        if (principal.HasClaim(claim => claim.Type is MachineAuthentication.MachineClaim or ApiTokenAuthentication.TokenClaim)
            || principal.Identity?.Name?.Trim() is not { Length: > 0 } account)
        {
            return false;
        }

        return options.AdminAccounts.Any(candidate => AccountKey.Matches(candidate, account))
            || (options.AdminGroup is { Length: > 0 } group && Groups(principal).Contains(group, StringComparer.OrdinalIgnoreCase));
    }

    public static string[] Groups(ClaimsPrincipal principal) =>
        principal.FindAll(ClaimTypes.Role)
            .Select(claim => claim.Value.Trim())
            .Where(group => group.Length > 0)
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .ToArray();

    /// <summary>
    /// The derived namespace, then <c>-2</c> to <c>-9</c> variants that fit 16 characters.
    /// </summary>
    public static string[] PersonalCandidates(string derived) =>
        Enumerable.Range(2, 8)
            .Select(number => $"{derived[..Math.Min(derived.Length, 14)].TrimEnd('-')}-{number}")
            .Prepend(derived)
            .Where(candidate => candidate != MarketplaceIdentity.OfficialNamespace && SourceIdPattern().IsMatch(candidate))
            .ToArray();

    /// <summary>
    /// Maps a username onto the manifest <c>source.id</c> charset: 2–16 lowercase ASCII
    /// letters, digits, or single hyphens, starting with a letter.
    /// </summary>
    public static string NamespaceFor(string username)
    {
        var builder = new StringBuilder(username.Length);
        var pendingHyphen = false;
        foreach (var ch in username.ToLowerInvariant())
        {
            if (ch is >= 'a' and <= 'z' or >= '0' and <= '9')
            {
                if (pendingHyphen && builder.Length > 0)
                {
                    builder.Append('-');
                }

                pendingHyphen = false;
                builder.Append(ch);
            }
            else
            {
                pendingHyphen = true;
            }
        }

        var candidate = builder.ToString();
        if (candidate.Length == 0)
        {
            // Nothing ASCII survives (иван, ___): a short hash keeps the namespace stable and distinct.
            candidate = "u-" + Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes(username.ToLowerInvariant())))[..8];
        }
        else if (!char.IsAsciiLetter(candidate[0]))
        {
            candidate = "u-" + candidate;
        }

        if (candidate.Length > 16)
        {
            candidate = candidate[..16].TrimEnd('-');
        }

        if (candidate.Length < 2)
        {
            candidate += "-x";
        }

        return SourceIdPattern().IsMatch(candidate) ? candidate : throw new InvalidOperationException($"Could not derive a namespace from {username}.");
    }

    /// <summary>official, team, or personal, from the namespace's row; a namespace nobody claimed yet is personal.</summary>
    public static string Lane(string ns, Publisher? publisher) =>
        ns == MarketplaceIdentity.OfficialNamespace ? "official"
        : publisher?.Kind == PublisherKind.Team ? "team"
        : "personal";

    [GeneratedRegex("^[a-z](?:[a-z0-9]|-(?=[a-z0-9])){1,15}$")]
    public static partial Regex SourceIdPattern();
}
