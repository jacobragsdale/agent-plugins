using Marketplace.Api.Access;
using Marketplace.Api.Auth;
using Marketplace.Api.Data;
using Marketplace.Api.Notifications;
using Microsoft.EntityFrameworkCore;

namespace Marketplace.Api.Teams;

/// <summary><see cref="Role"/> is <c>owner</c>, <c>publisher</c>, or <c>member</c>.</summary>
public sealed record TeamMemberView(string Account, string DisplayName, string Role, DateTime JoinedAt);

/// <summary>Everyone in the AD or Entra group holds <see cref="Role"/> in the team.</summary>
public sealed record TeamGroupView(string Group, string Role, string AddedBy, DateTime AddedAt);

/// <summary>A CI identity signed in with OIDC that may publish to the team.</summary>
public sealed record OidcPublisherView(string Subject, string AddedBy, DateTime AddedAt);

/// <summary>
/// <see cref="Role"/> is the caller's: <c>owner</c>, <c>publisher</c>, <c>member</c>, or <c>admin</c> for an admin who is
/// not a member. <see cref="StarterKit"/> is the bundle the team pins for its members (<c>ns/id</c>).
/// </summary>
public sealed record TeamView(
    string Namespace,
    string DisplayName,
    Visibility Visibility,
    string Role,
    TeamMemberView[] Members,
    TeamGroupView[] Groups,
    OidcPublisherView[] OidcPublishers,
    string? StarterKit);

public sealed record TeamSummary(string Namespace, string DisplayName, Visibility Visibility, string Role, int MemberCount);

public sealed record CreateTeamRequest(string? Namespace, string? DisplayName, Visibility? Visibility);

public sealed record RenameTeamRequest(string? DisplayName);

/// <summary><see cref="Role"/> is <c>owner</c>, <c>publisher</c> (the default), or <c>member</c>.</summary>
public sealed record MemberRequest(string? Account, string? Role);

/// <summary><see cref="Role"/> is <c>owner</c>, <c>publisher</c>, or <c>member</c> (the default).</summary>
public sealed record GroupRequest(string? Group, string? Role);

public sealed record StarterKitRequest(string? Bundle);

public sealed record OidcPublisherRequest(string? Subject);

public sealed record TransferRequest(string? Account);

public sealed record DirectoryView(PersonView[] People, TeamRef[] Teams);

/// <summary>
/// Teams anyone can create. Owners manage the team (members and their roles, AD group bindings, CI publishers,
/// tokens, the starter kit, the name, visibility) and its destructive actions; publishers publish and withdraw;
/// members see and install everything the team has, private items included.
/// </summary>
public sealed class TeamService(MarketplaceDbContext db, AccessService access, UserDirectory users, NotificationService notifications, TimeProvider timeProvider)
{
    public const int MaxDirectoryResults = 10;
    public const int MaxGroups = 50;

    public async Task<TeamView> CreateAsync(MarketplaceIdentity identity, CreateTeamRequest request, CancellationToken cancellationToken)
    {
        var ns = request.Namespace?.Trim() ?? string.Empty;
        if (!IdentityResolver.SourceIdPattern().IsMatch(ns) || ns == MarketplaceIdentity.OfficialNamespace)
        {
            throw new ProblemException(422, $"\"{ns}\" can't be a team name. Use 2 to 16 lowercase letters, digits, and single hyphens, starting with a letter.");
        }

        if (identity.UserId is not { } userId)
        {
            throw new ProblemException(403, "Only a person can create a team.");
        }

        var displayName = DisplayName(request.DisplayName);
        var visibility = request.Visibility ?? Visibility.Private;
        if (visibility == Visibility.Inherit)
        {
            throw new ProblemException(422, "A team is public or private.");
        }

        var now = timeProvider.GetUtcNow().UtcDateTime;
        await using var transaction = await db.Database.BeginTransactionAsync(cancellationToken);
        await db.LockNamespaceAsync(ns, cancellationToken);
        if (await db.Publishers.AnyAsync(publisher => publisher.Namespace == ns, cancellationToken)
            || await db.Users.AnyAsync(user => user.Namespace == ns, cancellationToken))
        {
            throw new ProblemException(409, $"The name {ns} is taken. Pick another.");
        }

        db.Publishers.Add(new Publisher { Namespace = ns, DisplayName = displayName, Kind = PublisherKind.Team, FirstSeenAt = now });
        db.TeamMembers.Add(new TeamMember { Namespace = ns, UserId = userId, Role = TeamRole.Owner, JoinedAt = now });
        if (visibility == Visibility.Private)
        {
            db.AccessRules.Add(new AccessRule { Target = ns, Visibility = Visibility.Private, UpdatedBy = identity.Account, UpdatedAt = now });
        }

        db.Audit(identity.Account, "team.create", ns, displayName, now);
        await db.SaveChangesAsync(cancellationToken);
        await transaction.CommitAsync(cancellationToken);
        return await ViewAsync(identity with { Teams = [.. identity.Teams, new TeamMembership(ns, displayName, TeamRole.Owner)] }, ns, cancellationToken);
    }

    /// <summary>The caller's teams, direct and through group bindings.</summary>
    public async Task<List<TeamSummary>> ListAsync(MarketplaceIdentity identity, CancellationToken cancellationToken)
    {
        var namespaces = identity.Teams.Select(team => team.Namespace).ToArray();
        var counts = await db.TeamMembers.AsNoTracking()
            .Where(member => namespaces.Contains(member.Namespace))
            .GroupBy(member => member.Namespace)
            .Select(group => new { Namespace = group.Key, Count = group.Count() })
            .ToDictionaryAsync(group => group.Namespace, group => group.Count, StringComparer.Ordinal, cancellationToken);
        var rules = await access.RulesAsync(cancellationToken);
        return identity.Teams
            .Select(team => new TeamSummary(team.Namespace, team.DisplayName, VisibilityOf(rules, team.Namespace), RoleText(team.Role), counts.GetValueOrDefault(team.Namespace)))
            .ToList();
    }

    public async Task<TeamView> GetAsync(MarketplaceIdentity identity, string ns, CancellationToken cancellationToken)
    {
        if (!identity.InTeam(ns) && !identity.IsAdmin)
        {
            throw ProblemException.NotFound($"The team {ns}");
        }

        return await ViewAsync(identity, ns, cancellationToken);
    }

    public async Task<TeamView> RenameAsync(MarketplaceIdentity identity, string ns, RenameTeamRequest request, CancellationToken cancellationToken)
    {
        var team = await OwnedTeamAsync(identity, ns, cancellationToken);
        team.DisplayName = DisplayName(request.DisplayName);
        db.Audit(identity.Account, "team.rename", ns, team.DisplayName, timeProvider.GetUtcNow().UtcDateTime);
        await db.SaveChangesAsync(cancellationToken);
        return await ViewAsync(identity, ns, cancellationToken);
    }

    /// <summary>Adds a person, or changes their role. The team keeps at least one direct owner.</summary>
    public async Task<TeamView> SetMemberAsync(MarketplaceIdentity identity, string ns, MemberRequest request, CancellationToken cancellationToken)
    {
        var team = await OwnedTeamAsync(identity, ns, cancellationToken);
        var account = request.Account?.Trim() ?? string.Empty;
        if (account.Length is 0 or > AccessService.MaxEntryLength)
        {
            throw new ProblemException(422, $"Name the person by their Windows account, up to {AccessService.MaxEntryLength} characters.");
        }

        var role = ParseRole(request.Role, TeamRole.Publisher);
        var user = await users.NameAsync(account, cancellationToken);
        var now = timeProvider.GetUtcNow().UtcDateTime;
        var members = await db.TeamMembers.Where(member => member.Namespace == ns).ToListAsync(cancellationToken);
        var existing = members.FirstOrDefault(member => member.UserId == user.Id);
        if (existing is null)
        {
            db.TeamMembers.Add(new TeamMember { Namespace = ns, UserId = user.Id, Role = role, JoinedAt = now });
            var can = role == TeamRole.Member ? "You can install everything it shares with the team." : "You can publish there now.";
            notifications.Notify([user.Id], identity.UserId, "team.added", $"{identity.DisplayName} added you to {team.DisplayName}. {can}", $"/teams/{ns}");
        }
        else
        {
            existing.Role = role;
            RequireAnOwner(members);
        }

        db.Audit(identity.Account, "team.member.set", ns, $"{user.Account} ({RoleText(role)})", now);
        await db.SaveChangesAsync(cancellationToken);
        return await ViewAsync(identity, ns, cancellationToken);
    }

    /// <summary>An owner removes anyone; any member removes themselves (leaves). The last owner can't go.</summary>
    public async Task RemoveMemberAsync(MarketplaceIdentity identity, string ns, string? account, CancellationToken cancellationToken)
    {
        account = account?.Trim() ?? string.Empty;
        var leaving = account.Length > 0 && identity.UserId is not null && AccountKey.Canonical(account) == AccountKey.Canonical(identity.Account);
        if (!leaving)
        {
            await OwnedTeamAsync(identity, ns, cancellationToken);
        }
        else if (!identity.InTeam(ns))
        {
            throw ProblemException.NotFound($"The team {ns}");
        }

        var members = await db.TeamMembers.Include(member => member.User).Where(member => member.Namespace == ns).ToListAsync(cancellationToken);
        var key = AccountKey.Canonical(account);
        var removed = members
            .Where(member => leaving ? member.UserId == identity.UserId : member.User.Key == key || (!AccountKey.HasDomain(key) && AccountKey.Username(member.User.Key) == key))
            .ToList();
        if (removed.Count != 1)
        {
            throw removed.Count == 0
                ? ProblemException.NotFound($"{account} in the team {ns}")
                : new ProblemException(409, $"More than one member is called {account}. Name them with their domain, like CONTOSO\\{account}.");
        }

        RequireAnOwner(members.Except(removed).ToList());
        db.TeamMembers.RemoveRange(removed);
        db.Audit(identity.Account, "team.member.remove", ns, removed[0].User.Account, timeProvider.GetUtcNow().UtcDateTime);
        await db.SaveChangesAsync(cancellationToken);
    }

    /// <summary>Binds an AD or Entra group to a role in the team, or changes the role of a bound group.</summary>
    public async Task<TeamView> SetGroupAsync(MarketplaceIdentity identity, string ns, GroupRequest request, CancellationToken cancellationToken)
    {
        await OwnedTeamAsync(identity, ns, cancellationToken);
        var group = request.Group?.Trim() ?? string.Empty;
        if (group.Length is 0 or > AccessService.MaxEntryLength)
        {
            throw new ProblemException(422, $"Name the AD group (its CN), up to {AccessService.MaxEntryLength} characters.");
        }

        var role = ParseRole(request.Role, TeamRole.Member);
        var bindings = await db.TeamGroupBindings.Where(binding => binding.Namespace == ns).ToListAsync(cancellationToken);
        var now = timeProvider.GetUtcNow().UtcDateTime;
        var existing = bindings.FirstOrDefault(binding => string.Equals(binding.Group, group, StringComparison.OrdinalIgnoreCase));
        if (existing is null)
        {
            if (bindings.Count >= MaxGroups)
            {
                throw new ProblemException(422, $"A team binds at most {MaxGroups} groups.");
            }

            db.TeamGroupBindings.Add(new TeamGroupBinding { Namespace = ns, Group = group, Role = role, AddedBy = identity.Account, AddedAt = now });
        }
        else
        {
            existing.Role = role;
        }

        db.Audit(identity.Account, "team.group.set", ns, $"{group} ({RoleText(role)})", now);
        await db.SaveChangesAsync(cancellationToken);
        return await ViewAsync(identity, ns, cancellationToken);
    }

    public async Task RemoveGroupAsync(MarketplaceIdentity identity, string ns, string group, CancellationToken cancellationToken)
    {
        await OwnedTeamAsync(identity, ns, cancellationToken);
        var lowered = group.Trim().ToLowerInvariant();
        var removed = await db.TeamGroupBindings.Where(binding => binding.Namespace == ns && binding.Group.ToLower() == lowered).ToListAsync(cancellationToken);
        if (removed.Count == 0)
        {
            throw ProblemException.NotFound($"The group {group} in the team {ns}");
        }

        db.TeamGroupBindings.RemoveRange(removed);
        db.Audit(identity.Account, "team.group.remove", ns, removed[0].Group, timeProvider.GetUtcNow().UtcDateTime);
        await db.SaveChangesAsync(cancellationToken);
    }

    /// <summary>Pins one of the team's bundles for its members, or (null) unpins it.</summary>
    public async Task<TeamView> SetStarterKitAsync(MarketplaceIdentity identity, string ns, StarterKitRequest request, CancellationToken cancellationToken)
    {
        var team = await OwnedTeamAsync(identity, ns, cancellationToken);
        if (request.Bundle is { Length: > 0 } bundle)
        {
            var (bundleNs, bundleId) = AccessService.Split(bundle.Trim());
            if (bundleId is null || !await db.Bundles.AnyAsync(candidate => candidate.Namespace == bundleNs && candidate.BundleId == bundleId, cancellationToken))
            {
                throw new ProblemException(422, $"There is no bundle {bundle}. A starter kit is a bundle, named like {ns}/starter.");
            }

            var viewer = await access.ViewerAsync(identity, cancellationToken);
            if (!viewer.CanSee(bundleNs, bundleId))
            {
                throw new ProblemException(422, $"There is no bundle {bundle}. A starter kit is a bundle, named like {ns}/starter.");
            }

            team.StarterKitNamespace = bundleNs;
            team.StarterKitBundleId = bundleId;
        }
        else
        {
            team.StarterKitNamespace = null;
            team.StarterKitBundleId = null;
        }

        db.Audit(identity.Account, "team.starter-kit", ns, request.Bundle, timeProvider.GetUtcNow().UtcDateTime);
        await db.SaveChangesAsync(cancellationToken);
        return await ViewAsync(identity, ns, cancellationToken);
    }

    /// <summary>Lets a CI identity signed in with OIDC (its exact subject, such as <c>github:contoso/skills</c>) publish to the team.</summary>
    public async Task<TeamView> AddOidcPublisherAsync(MarketplaceIdentity identity, string ns, OidcPublisherRequest request, CancellationToken cancellationToken)
    {
        await OwnedTeamAsync(identity, ns, cancellationToken);
        var subject = request.Subject?.Trim() ?? string.Empty;
        if (subject.Length is 0 or > AccessService.MaxEntryLength || !subject.Contains(':'))
        {
            throw new ProblemException(422, "Name the pipeline by its subject, such as github:contoso/skills or app:<object id>.");
        }

        var now = timeProvider.GetUtcNow().UtcDateTime;
        if (!await db.NamespacePublishers.AnyAsync(machine => machine.Namespace == ns && machine.Subject.ToLower() == subject.ToLower(), cancellationToken))
        {
            db.NamespacePublishers.Add(new NamespacePublisher { Namespace = ns, Subject = subject, AddedBy = identity.Account, AddedAt = now });
            db.Audit(identity.Account, "team.oidc.add", ns, subject, now);
            await db.SaveChangesAsync(cancellationToken);
        }

        return await ViewAsync(identity, ns, cancellationToken);
    }

    public async Task RemoveOidcPublisherAsync(MarketplaceIdentity identity, string ns, string subject, CancellationToken cancellationToken)
    {
        await OwnedTeamAsync(identity, ns, cancellationToken);
        var lowered = subject.Trim().ToLowerInvariant();
        var removed = await db.NamespacePublishers.Where(machine => machine.Namespace == ns && machine.Subject.ToLower() == lowered).ToListAsync(cancellationToken);
        if (removed.Count == 0)
        {
            throw ProblemException.NotFound($"The pipeline {subject} in the team {ns}");
        }

        db.NamespacePublishers.RemoveRange(removed);
        db.Audit(identity.Account, "team.oidc.remove", ns, removed[0].Subject, timeProvider.GetUtcNow().UtcDateTime);
        await db.SaveChangesAsync(cancellationToken);
    }

    /// <summary>
    /// Deletes a team that never published a package or bundle, with its members and rules. An admin may also delete
    /// one that did: its packages are revoked so every PC removes them, and the namespace stays reserved with no
    /// members, because installed skill names are built from it.
    /// </summary>
    public async Task DeleteAsync(MarketplaceIdentity identity, string ns, CancellationToken cancellationToken)
    {
        var team = await OwnedTeamAsync(identity, ns, cancellationToken);
        var now = timeProvider.GetUtcNow().UtcDateTime;
        await using var transaction = await db.Database.BeginTransactionAsync(cancellationToken);
        await db.LockNamespaceAsync(ns, cancellationToken);
        var packages = await db.Packages.Where(package => package.Namespace == ns).ToListAsync(cancellationToken);
        var used = packages.Count > 0 || await db.Bundles.AnyAsync(bundle => bundle.Namespace == ns, cancellationToken);
        if (used && !identity.IsAdmin)
        {
            throw new ProblemException(409, $"{team.DisplayName} has packages or bundles, so it can't be deleted.");
        }

        var prefix = ns + "/";
        foreach (var package in packages.Where(package => package.RevokedAt is null))
        {
            package.RevokedAt = now;
            package.RevokedBy = identity.Account;
            package.RevokedByAdmin = true;
        }

        team.StarterKitNamespace = null;
        team.StarterKitBundleId = null;
        await db.SaveChangesAsync(cancellationToken);
        await db.Publishers.Where(publisher => publisher.StarterKitNamespace == ns).ExecuteUpdateAsync(setters => setters.SetProperty(publisher => publisher.StarterKitNamespace, (string?)null).SetProperty(publisher => publisher.StarterKitBundleId, (string?)null), cancellationToken);
        await db.Bundles.Where(bundle => bundle.Namespace == ns).ExecuteDeleteAsync(cancellationToken);
        await db.TeamMembers.Where(member => member.Namespace == ns).ExecuteDeleteAsync(cancellationToken);
        await db.TeamGroupBindings.Where(binding => binding.Namespace == ns).ExecuteDeleteAsync(cancellationToken);
        await db.NamespacePublishers.Where(machine => machine.Namespace == ns).ExecuteDeleteAsync(cancellationToken);
        await db.ApiTokens.Where(token => token.Namespace == ns).ExecuteDeleteAsync(cancellationToken);
        await db.AccessRules.Where(rule => rule.Target == ns || rule.Target.StartsWith(prefix)).ExecuteDeleteAsync(cancellationToken);
        if (!used)
        {
            db.Publishers.Remove(team);
        }
        else
        {
            // The name stays reserved, and private: its revoked ids go only to people who had them installed.
            db.AccessRules.Add(new AccessRule { Target = ns, Visibility = Visibility.Private, UpdatedBy = identity.Account, UpdatedAt = now });
        }

        db.Audit(identity.Account, "team.delete", ns, used ? $"revoked {packages.Count} packages" : null, now);
        await db.SaveChangesAsync(cancellationToken);
        await transaction.CommitAsync(cancellationToken);
    }

    /// <summary>
    /// An admin hands a personal namespace to someone else, for a departed owner: it becomes a team the new person
    /// owns, so the namespace, and every installed skill name built from it, stays the same.
    /// </summary>
    public async Task TransferAsync(MarketplaceIdentity identity, string ns, TransferRequest request, CancellationToken cancellationToken)
    {
        var account = request.Account?.Trim() ?? string.Empty;
        if (account.Length is 0 or > AccessService.MaxEntryLength)
        {
            throw new ProblemException(422, $"Name the new owner by their Windows account, up to {AccessService.MaxEntryLength} characters.");
        }

        var user = await users.NameAsync(account, cancellationToken);
        var now = timeProvider.GetUtcNow().UtcDateTime;
        await using var transaction = await db.Database.BeginTransactionAsync(cancellationToken);
        await db.LockNamespaceAsync(ns, cancellationToken);
        var publisher = await db.Publishers.Include(candidate => candidate.Owner).SingleOrDefaultAsync(candidate => candidate.Namespace == ns, cancellationToken)
            ?? throw ProblemException.NotFound($"The namespace {ns}");
        if (publisher.Kind != PublisherKind.Personal)
        {
            throw new ProblemException(409, $"{ns} is not a personal namespace. Change a team's owners on its team page.");
        }

        var previous = publisher.Owner?.Account ?? "nobody";
        publisher.Kind = PublisherKind.Team;
        publisher.OwnerUserId = null;
        // The previous owner gets a fresh personal namespace at their next sign-in.
        await db.Users.Where(candidate => candidate.Namespace == ns).ExecuteUpdateAsync(setters => setters.SetProperty(candidate => candidate.Namespace, (string?)null), cancellationToken);
        db.TeamMembers.Add(new TeamMember { Namespace = ns, UserId = user.Id, Role = TeamRole.Owner, JoinedAt = now });
        db.Audit(identity.Account, "namespace.transfer", ns, $"from {previous} to {user.Account}", now);
        notifications.Notify([user.Id], identity.UserId, "team.added", $"An admin gave you {publisher.DisplayName} ({ns}). You own it as a team now.", $"/teams/{ns}");
        await db.SaveChangesAsync(cancellationToken);
        await transaction.CommitAsync(cancellationToken);
    }

    /// <summary>People who have signed in, and teams the caller may see, whose name or account contains <paramref name="query"/>.</summary>
    public async Task<DirectoryView> DirectoryAsync(MarketplaceIdentity identity, string? query, CancellationToken cancellationToken)
    {
        var text = query?.Trim() ?? string.Empty;
        if (text.Length == 0)
        {
            return new DirectoryView([], []);
        }

        const string escape = "\\";
        var pattern = "%" + text.Replace(escape, escape + escape).Replace("%", escape + "%").Replace("_", escape + "_") + "%";
        var people = await db.Users.AsNoTracking()
            .Where(user => user.LastSeenAt != null && (EF.Functions.ILike(user.Account, pattern, escape) || EF.Functions.ILike(user.DisplayName, pattern, escape)))
            .OrderBy(user => user.DisplayName)
            .Take(MaxDirectoryResults)
            .Select(user => new PersonView(user.Account, user.DisplayName))
            .ToArrayAsync(cancellationToken);
        var teams = await db.Publishers.AsNoTracking()
            .Where(publisher => publisher.Kind == PublisherKind.Team && db.TeamMembers.Any(member => member.Namespace == publisher.Namespace)
                && (EF.Functions.ILike(publisher.Namespace, pattern, escape) || EF.Functions.ILike(publisher.DisplayName, pattern, escape)))
            .OrderBy(publisher => publisher.Namespace)
            .ToListAsync(cancellationToken);
        var viewer = await access.ViewerAsync(identity, cancellationToken);
        return new DirectoryView(
            people,
            teams.Where(team => viewer.CanSee(team.Namespace, null))
                .Take(MaxDirectoryResults)
                .Select(team => new TeamRef(team.Namespace, team.DisplayName))
                .ToArray());
    }

    private async Task<TeamView> ViewAsync(MarketplaceIdentity identity, string ns, CancellationToken cancellationToken)
    {
        var team = await TeamAsync(ns, cancellationToken);
        var members = await db.TeamMembers.AsNoTracking().Include(member => member.User).Where(member => member.Namespace == ns).OrderBy(member => member.JoinedAt).ToListAsync(cancellationToken);
        var groups = await db.TeamGroupBindings.AsNoTracking().Where(binding => binding.Namespace == ns).OrderBy(binding => binding.Group).ToListAsync(cancellationToken);
        var machines = await db.NamespacePublishers.AsNoTracking().Where(machine => machine.Namespace == ns).OrderBy(machine => machine.Subject).ToListAsync(cancellationToken);
        var mine = identity.Teams.FirstOrDefault(membership => membership.Namespace == ns);
        return new TeamView(
            ns,
            team.DisplayName,
            VisibilityOf(await access.RulesAsync(cancellationToken), ns),
            mine is null ? "admin" : RoleText(mine.Role),
            members.Select(member => new TeamMemberView(member.User.Account, member.User.DisplayName, RoleText(member.Role), member.JoinedAt)).ToArray(),
            groups.Select(binding => new TeamGroupView(binding.Group, RoleText(binding.Role), binding.AddedBy, binding.AddedAt)).ToArray(),
            identity.IsTeamOwner(ns) ? machines.Select(machine => new OidcPublisherView(machine.Subject, machine.AddedBy, machine.AddedAt)).ToArray() : [],
            team.StarterKitNamespace is { } kitNs ? $"{kitNs}/{team.StarterKitBundleId}" : null);
    }

    private async Task<Publisher> TeamAsync(string ns, CancellationToken cancellationToken) =>
        await db.Publishers.SingleOrDefaultAsync(publisher => publisher.Namespace == ns && publisher.Kind == PublisherKind.Team, cancellationToken)
        ?? throw ProblemException.NotFound($"The team {ns}");

    private async Task<Publisher> OwnedTeamAsync(MarketplaceIdentity identity, string ns, CancellationToken cancellationToken)
    {
        if (!identity.InTeam(ns) && !identity.IsAdmin)
        {
            throw ProblemException.NotFound($"The team {ns}");
        }

        var team = await TeamAsync(ns, cancellationToken);
        return identity.IsTeamOwner(ns) ? team : throw new ProblemException(403, $"Only the owners of {team.DisplayName} can do that.");
    }

    public static TeamRole ParseRole(string? role, TeamRole fallback) => role?.Trim().ToLowerInvariant() switch
    {
        null or "" => fallback,
        "owner" => TeamRole.Owner,
        "publisher" => TeamRole.Publisher,
        "member" => TeamRole.Member,
        var other => throw new ProblemException(422, $"A role is owner, publisher, or member, not {other}."),
    };

    public static string RoleText(TeamRole role) => role.ToString().ToLowerInvariant();

    private static void RequireAnOwner(IReadOnlyCollection<TeamMember> members)
    {
        if (!members.Any(member => member.Role == TeamRole.Owner))
        {
            throw new ProblemException(409, "A team needs an owner. Make someone else an owner first.");
        }
    }

    private static Visibility VisibilityOf(IReadOnlyDictionary<string, Rule> rules, string ns) =>
        AccessService.Effective(rules, ns, null).Private ? Visibility.Private : Visibility.Public;

    private static string DisplayName(string? requested)
    {
        var name = requested?.Trim() ?? string.Empty;
        return name.Length is > 0 and <= 120 ? name : throw new ProblemException(422, "A team's name is 1 to 120 characters.");
    }
}
