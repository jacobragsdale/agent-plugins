using System.Security.Claims;
using Marketplace.Api.Configuration;
using Marketplace.Api.Data;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.Options;
using Npgsql;

namespace Marketplace.Api.Auth;

/// <summary>
/// The authentication boundary: turns a signed-in principal into a <see cref="MarketplaceIdentity"/> with a stable
/// <see cref="User"/> row, its personal namespace (provisioned on first sign-in), its teams (direct and through
/// AD/Entra group bindings), and whether it is blocked. Every other part of the server compares user ids.
/// </summary>
public sealed class UserDirectory(MarketplaceDbContext db, IOptions<AuthOptions> auth, TimeProvider timeProvider)
{
    private static readonly TimeSpan Refresh = TimeSpan.FromDays(1);

    public async Task<MarketplaceIdentity> SettleAsync(ClaimsPrincipal principal, CancellationToken cancellationToken)
    {
        var account = principal.Identity?.Name?.Trim();
        if (string.IsNullOrEmpty(account))
        {
            throw new InvalidOperationException("The authenticated principal has no name.");
        }

        var options = auth.Value;
        if (principal.FindFirst(ApiTokenAuthentication.TokenClaim)?.Value is { } tokenId)
        {
            return await SettleTokenAsync(account, int.Parse(tokenId, System.Globalization.CultureInfo.InvariantCulture), cancellationToken);
        }

        if (principal.HasClaim(claim => claim.Type == MachineAuthentication.MachineClaim))
        {
            return await SettleMachineAsync(account, options, cancellationToken);
        }

        var groups = IdentityResolver.Groups(principal);
        var isAdmin = IdentityResolver.IsAdmin(principal, options);
        var displayName = principal.FindFirst(ClaimTypes.GivenName) is { Value.Length: > 0 } given
            ? $"{given.Value} {principal.FindFirst(ClaimTypes.Surname)?.Value}".Trim()
            : AccountKey.Username(account);
        var user = await SignInAsync(account, displayName, cancellationToken);

        var personal = await db.Publishers.AsNoTracking()
            .Where(publisher => publisher.OwnerUserId == user.Id && publisher.Kind == PublisherKind.Personal)
            .Select(publisher => publisher.Namespace)
            .ToListAsync(cancellationToken);
        var direct = await db.TeamMembers.AsNoTracking()
            .Where(member => member.UserId == user.Id)
            .Join(db.Publishers, member => member.Namespace, publisher => publisher.Namespace, (member, publisher) => new TeamMembership(member.Namespace, publisher.DisplayName, member.Role))
            .ToListAsync(cancellationToken);
        var lowered = groups.Select(group => group.ToLowerInvariant()).ToArray();
        var bound = lowered.Length == 0 ? [] : await db.TeamGroupBindings.AsNoTracking()
            .Where(binding => lowered.Contains(binding.Group.ToLower()))
            .Join(db.Publishers, binding => binding.Namespace, publisher => publisher.Namespace, (binding, publisher) => new TeamMembership(binding.Namespace, publisher.DisplayName, binding.Role))
            .ToListAsync(cancellationToken);
        var teams = direct.Concat(bound)
            .GroupBy(team => team.Namespace, StringComparer.Ordinal)
            .Select(group => group.MaxBy(team => team.Role)!)
            .OrderBy(team => team.Namespace, StringComparer.Ordinal)
            .ToArray();
        var official = isAdmin || options.OfficialPublishers.Any(candidate => AccountKey.Matches(candidate, account));
        var blocked = await db.Blocks.AnyAsync(block => block.UserId == user.Id, cancellationToken);
        IEnumerable<string> own = user.Namespace is { } home ? personal.Prepend(home).Distinct() : personal;
        return new MarketplaceIdentity(
            user.Account,
            user.Namespace ?? string.Empty,
            user.DisplayName,
            isAdmin,
            [.. own, .. official ? [MarketplaceIdentity.OfficialNamespace] : Array.Empty<string>(), .. teams.Where(team => team.Role >= TeamRole.Publisher).Select(team => team.Namespace)],
            groups)
        {
            UserId = user.Id,
            Teams = teams,
            IsBlocked = blocked && !isAdmin,
        };
    }

    /// <summary>
    /// The user an owner or admin names (a team member, a share-list entry, a block): the user with that key; for a
    /// bare username, the one signed-in user with that username if there is exactly one; otherwise a new row that the
    /// person's first sign-in adopts.
    /// </summary>
    public async Task<User> NameAsync(string account, CancellationToken cancellationToken)
    {
        account = account.Trim();
        var key = AccountKey.Canonical(account);
        if (await db.Users.SingleOrDefaultAsync(user => user.Key == key, cancellationToken) is { } existing)
        {
            return existing;
        }

        if (!AccountKey.HasDomain(key))
        {
            var suffix = "\\" + key;
            var sameName = await db.Users.Where(user => user.Key.EndsWith(suffix)).Take(2).ToListAsync(cancellationToken);
            if (sameName is [var only])
            {
                return only;
            }
        }

        await db.Database.ExecuteSqlAsync(
            $"""
            INSERT INTO "Users" ("Key", "Account", "DisplayName", "CreatedAt") VALUES ({key}, {account}, {Clip(AccountKey.Username(account), 120)}, {timeProvider.GetUtcNow().UtcDateTime})
            ON CONFLICT ("Key") DO NOTHING
            """,
            cancellationToken);
        return await db.Users.SingleAsync(user => user.Key == key, cancellationToken);
    }

    /// <summary>Finds the signed-in person's row, adopting one named before they signed in, and keeps their name current.</summary>
    private async Task<User> SignInAsync(string account, string displayName, CancellationToken cancellationToken)
    {
        var now = timeProvider.GetUtcNow().UtcDateTime;
        var key = AccountKey.Canonical(account);
        displayName = Clip(displayName, 120);
        account = Clip(account, 256);
        var user = await db.Users.SingleOrDefaultAsync(candidate => candidate.Key == key, cancellationToken);
        if (user is null && AccountKey.HasDomain(key))
        {
            // Someone added "jane" to a team before CORP\jane ever signed in: that row is hers now.
            var bare = AccountKey.Username(key);
            await db.Database.ExecuteSqlAsync(
                $"""UPDATE "Users" SET "Key" = {key} WHERE "Key" = {bare} AND NOT EXISTS (SELECT 1 FROM "Users" WHERE "Key" = {key})""",
                cancellationToken);
            user = await db.Users.SingleOrDefaultAsync(candidate => candidate.Key == key, cancellationToken);
        }

        if (user is null)
        {
            await db.Database.ExecuteSqlAsync(
                $"""
                INSERT INTO "Users" ("Key", "Account", "DisplayName", "CreatedAt", "LastSeenAt") VALUES ({key}, {account}, {displayName}, {now}, {now})
                ON CONFLICT ("Key") DO NOTHING
                """,
                cancellationToken);
            user = await db.Users.SingleAsync(candidate => candidate.Key == key, cancellationToken);
        }

        if (user.LastSeenAt is null || now - user.LastSeenAt > Refresh || user.Account != account || user.DisplayName != displayName)
        {
            user.Account = account;
            user.DisplayName = displayName;
            user.LastSeenAt = now;
            await db.SaveChangesAsync(cancellationToken);
        }

        if (user.Namespace is null)
        {
            await ProvisionNamespaceAsync(user, now, cancellationToken);
        }

        db.Entry(user).State = EntityState.Detached;
        return user;
    }

    /// <summary>
    /// Gives a person their namespace on first sign-in, so publishing never races to claim one: the derived name, a
    /// <c>u-</c> name, or the first numbered alternative that no team or other person holds.
    /// </summary>
    private async Task ProvisionNamespaceAsync(User user, DateTime now, CancellationToken cancellationToken)
    {
        var username = AccountKey.Username(user.Key);
        var plain = IdentityResolver.NamespaceFor(username);
        var prefixed = IdentityResolver.NamespaceFor("u-" + username);
        var candidates = IdentityResolver.PersonalCandidates(plain).Concat(IdentityResolver.PersonalCandidates(prefixed)).Distinct().ToArray();
        await using var transaction = await db.Database.BeginTransactionAsync(cancellationToken);
        await db.LockNamespaceAsync("personal-namespaces", cancellationToken);
        await db.Entry(user).ReloadAsync(cancellationToken);
        if (user.Namespace is not null)
        {
            await transaction.CommitAsync(cancellationToken);
            return;
        }

        var taken = await db.Publishers.Where(publisher => candidates.Contains(publisher.Namespace)).Select(publisher => publisher.Namespace)
            .Union(db.Users.Where(other => other.Namespace != null && candidates.Contains(other.Namespace)).Select(other => other.Namespace!))
            .Union(db.Packages.Where(package => candidates.Contains(package.Namespace)).Select(package => package.Namespace))
            .ToListAsync(cancellationToken);
        // ponytail: nine people deriving one name leaves the tenth without a personal namespace; add Auth:NamespaceOverrides if it happens.
        if (candidates.FirstOrDefault(candidate => !taken.Contains(candidate)) is not { } ns)
        {
            await transaction.CommitAsync(cancellationToken);
            return;
        }

        db.Publishers.Add(new Publisher { Namespace = ns, DisplayName = user.DisplayName, Kind = PublisherKind.Personal, OwnerUserId = user.Id, FirstSeenAt = now });
        user.Namespace = ns;
        try
        {
            await db.SaveChangesAsync(cancellationToken);
            await transaction.CommitAsync(cancellationToken);
        }
        catch (DbUpdateException error) when (error.InnerException is PostgresException { SqlState: PostgresErrorCodes.UniqueViolation })
        {
            // Another request for the same person won; the next request reads their namespace.
            user.Namespace = null;
            db.ChangeTracker.Clear();
        }
    }

    /// <summary>A CI pipeline: the namespaces whose owners registered it, matched by its exact subject.</summary>
    private async Task<MarketplaceIdentity> SettleMachineAsync(string account, AuthOptions options, CancellationToken cancellationToken)
    {
        var subject = account.ToLowerInvariant();
        var teams = await db.NamespacePublishers.AsNoTracking()
            .Where(machine => machine.Subject.ToLower() == subject)
            .Join(db.Publishers, machine => machine.Namespace, publisher => publisher.Namespace, (machine, publisher) => new TeamMembership(machine.Namespace, publisher.DisplayName, TeamRole.Publisher))
            .ToListAsync(cancellationToken);
        var distinct = teams.DistinctBy(team => team.Namespace).OrderBy(team => team.Namespace, StringComparer.Ordinal).ToArray();
        List<string> official = options.OfficialPublishers.Any(candidate => string.Equals(candidate.Trim(), account, StringComparison.OrdinalIgnoreCase)) ? [MarketplaceIdentity.OfficialNamespace] : [];
        return new MarketplaceIdentity(account, string.Empty, account, IsAdmin: false, [.. official, .. distinct.Select(team => team.Namespace)], [])
        {
            IsMachine = true,
            Teams = distinct,
        };
    }

    /// <summary>A scoped token: a publisher of its namespace, or a reader that sees what the team's members see.</summary>
    private async Task<MarketplaceIdentity> SettleTokenAsync(string account, int tokenId, CancellationToken cancellationToken)
    {
        var token = await db.ApiTokens.AsNoTracking().SingleAsync(candidate => candidate.Id == tokenId, cancellationToken);
        var teamName = await db.Publishers.Where(publisher => publisher.Namespace == token.Namespace).Select(publisher => publisher.DisplayName).SingleAsync(cancellationToken);
        var publish = token.Scope == TokenScope.Publish;
        var bundle = token.BundleNamespace is { } bundleNs ? $"{bundleNs}/{token.BundleId}" : null;
        return new MarketplaceIdentity(account, string.Empty, account, IsAdmin: false, publish ? [token.Namespace] : [], [])
        {
            IsMachine = true,
            Token = new TokenAccess(token.Id, token.Name, token.Scope, token.Namespace, bundle),
            Teams = [new TeamMembership(token.Namespace, teamName, publish ? TeamRole.Publisher : TeamRole.Member)],
        };
    }

    private static string Clip(string text, int max) => text.Length <= max ? text : text[..max];
}
