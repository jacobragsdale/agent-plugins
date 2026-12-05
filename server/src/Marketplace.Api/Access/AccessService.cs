using Marketplace.Api.Auth;
using Marketplace.Api.Data;
using Marketplace.Api.Notifications;
using Marketplace.Api.Packages;
using Microsoft.EntityFrameworkCore;

namespace Marketplace.Api.Access;

public sealed record PersonView(string Account, string DisplayName);

public sealed record TeamRef(string Namespace, string DisplayName);

/// <summary>What <c>GET</c> and <c>PUT /api/v2/access/{ns}/{id?}</c> exchange.</summary>
public sealed record ShareView(string Target, Visibility Visibility, Visibility Effective, PersonView[] Users, TeamRef[] Teams, string[] Groups);

/// <summary>A <c>PUT</c> body. Without <see cref="Visibility"/>, any entry means private.</summary>
public sealed record ShareRequest(Visibility? Visibility, string[]? Users, string[]? Teams, string[]? Groups);

/// <summary>A share rule as decisions read it: the stored rule and the ids of the people on it.</summary>
public sealed record Rule(string Target, Visibility Visibility, int[] UserIds, string[] Teams, string[] Groups);

/// <summary>
/// What one caller may see, settled once per request. Insiders (a namespace's publishers and its team's members)
/// see everything in it, every version included. Anyone else sees what a rule or a bundle grant lets them, and
/// where that audience is broad (public, or an AD group) only versions whose MCP servers need no review or were
/// approved: an unapproved new version never hides the approved one before it.
/// </summary>
public sealed class Viewer(MarketplaceIdentity identity, IReadOnlyDictionary<string, Rule> rules, IReadOnlyDictionary<string, bool> granted, IReadOnlySet<string>? tokenBundleMembers)
{
    public MarketplaceIdentity Identity { get; } = identity;

    public IReadOnlyDictionary<string, Rule> Rules { get; } = rules;

    /// <summary>Whether the caller may see a namespace, package, or bundle by its rules alone.</summary>
    public bool CanSee(string ns, string? id) =>
        Identity.Insider(ns) || AccessService.Effective(Rules, ns, id) is var (isPrivate, lists) && (!isPrivate || lists.Any(Listed));

    /// <summary>
    /// The version of <paramref name="package"/> this caller installs, or null when they may not see it: the newest
    /// for insiders and narrow audiences, the newest reviewed one for broad audiences.
    /// </summary>
    public PackageVersion? Live(Package package)
    {
        if (package.RevokedAt is not null)
        {
            return null;
        }

        var id = package.CanonicalId;
        if (tokenBundleMembers is not null && !tokenBundleMembers.Contains(id))
        {
            return null;
        }

        if (Identity.Insider(package.Namespace))
        {
            return PublishService.LatestVersion(package);
        }

        return ReviewApplies(package) switch
        {
            null => null,
            true => PublishService.ReviewedVersion(package),
            false => PublishService.LatestVersion(package),
        };
    }

    /// <summary>
    /// Whether this caller reaches the package only through an audience that needs MCP review (public, or an AD
    /// group); null when no rule or grant lets them see it. Insiders never need review.
    /// </summary>
    public bool? ReviewApplies(Package package)
    {
        if (Identity.Insider(package.Namespace))
        {
            return false;
        }

        var byRule = CanSee(package.Namespace, package.PackageId);
        var byGrant = granted.TryGetValue(package.CanonicalId, out var grantNeedsReview);
        if (!byRule && !byGrant)
        {
            return null;
        }

        // Several paths to one package: the narrowest decides, so one that needs no review wins.
        return (!byRule || AccessService.NeedsReview(Rules, package.Namespace, package.PackageId)) && (!byGrant || grantNeedsReview);
    }

    /// <summary>Visible only because a share list or bundle grant names the caller: they are not an insider and it is private.</summary>
    public bool SharedWithYou(string ns, string? id) =>
        !Identity.Insider(ns) && AccessService.Effective(Rules, ns, id) is (true, var lists) && (lists.Any(Listed) || (id is not null && granted.ContainsKey($"{ns}/{id}")));

    /// <summary>Whether the caller may see the bundle, and with a bundle-scoped token, whether it is that bundle.</summary>
    public bool CanSeeBundle(Bundle bundle) =>
        (Identity.Token?.Bundle is not { } only || only == bundle.CanonicalId) && CanSee(bundle.Namespace, bundle.BundleId);

    private bool Listed(Rule? rule) =>
        rule is not null
        && ((Identity.UserId is { } user && rule.UserIds.Contains(user)) || rule.Teams.Any(Identity.InTeam) || rule.Groups.Any(Identity.InGroup));
}

/// <summary>
/// Who may see and install what. A namespace is public unless its rule says private; a package or bundle follows its
/// namespace unless its own rule says public or private. Private means the namespace's insiders plus the share list:
/// people, teams, and AD groups. Anything hidden answers 404 so clients treat it as gone.
/// </summary>
public sealed class AccessService(MarketplaceDbContext db, UserDirectory users, NotificationService notifications, TimeProvider timeProvider)
{
    public const int MaxEntries = 200;
    public const int MaxEntryLength = 256;

    private Dictionary<string, Rule>? _rules;
    private (MarketplaceIdentity Identity, Viewer Viewer)? _viewer;
    private List<Package>? _packages;

    /// <summary>Every rule, keyed by target, loaded once per request. A blocked person's personal namespace reads as private to them alone.</summary>
    public async Task<IReadOnlyDictionary<string, Rule>> RulesAsync(CancellationToken cancellationToken)
    {
        if (_rules is not null)
        {
            return _rules;
        }

        var stored = await db.AccessRules.AsNoTracking().ToListAsync(cancellationToken);
        var listed = (await db.AccessRuleUsers.AsNoTracking().Select(user => new { user.Target, user.UserId }).ToListAsync(cancellationToken))
            .ToLookup(user => user.Target, user => user.UserId, StringComparer.Ordinal);
        var rules = stored.ToDictionary(rule => rule.Target, rule => new Rule(rule.Target, rule.Visibility, listed[rule.Target].ToArray(), rule.Teams, rule.Groups), StringComparer.Ordinal);
        var hidden = await db.Publishers.AsNoTracking()
            .Where(publisher => publisher.Kind == PublisherKind.Personal && db.Blocks.Any(block => block.UserId == publisher.OwnerUserId))
            .Select(publisher => publisher.Namespace)
            .ToListAsync(cancellationToken);
        foreach (var ns in hidden)
        {
            foreach (var target in rules.Keys.Where(key => key.StartsWith(ns + "/", StringComparison.Ordinal)).Append(ns).ToArray())
            {
                rules[target] = new Rule(target, Visibility.Private, [], [], []);
            }
        }

        return _rules = rules;
    }

    /// <summary>The caller's view of the marketplace, with the bundle grants that reach them.</summary>
    public async Task<Viewer> ViewerAsync(MarketplaceIdentity identity, CancellationToken cancellationToken)
    {
        if (_viewer is { } cached && ReferenceEquals(cached.Identity, identity))
        {
            return cached.Viewer;
        }

        var rules = await RulesAsync(cancellationToken);
        var plain = new Viewer(identity, rules, new Dictionary<string, bool>(), null);
        var granted = new Dictionary<string, bool>(StringComparer.Ordinal);
        foreach (var bundle in await db.Bundles.AsNoTracking().Where(bundle => bundle.GrantTeamItems).ToListAsync(cancellationToken))
        {
            if (!plain.CanSeeBundle(bundle))
            {
                continue;
            }

            var needsReview = NeedsReview(rules, bundle.Namespace, bundle.BundleId);
            foreach (var member in bundle.Members.Where(member => member.StartsWith(bundle.Namespace + "/", StringComparison.Ordinal)))
            {
                granted[member] = granted.TryGetValue(member, out var other) ? other && needsReview : needsReview;
            }
        }

        HashSet<string>? tokenMembers = null;
        if (identity.Token?.Bundle is { } scoped)
        {
            var (bundleNs, bundleId) = Split(scoped);
            tokenMembers = (await db.Bundles.AsNoTracking().Where(bundle => bundle.Namespace == bundleNs && bundle.BundleId == bundleId).Select(bundle => bundle.Members).SingleOrDefaultAsync(cancellationToken) ?? [])
                .ToHashSet(StringComparer.Ordinal);
        }

        var viewer = new Viewer(identity, rules, granted, tokenMembers);
        _viewer = (identity, viewer);
        return viewer;
    }

    /// <summary>Whether <c>ns</c> or <c>ns/id</c> is private, and the rules whose lists share it.</summary>
    public static (bool Private, Rule?[] Lists) Effective(IReadOnlyDictionary<string, Rule> rules, string ns, string? id)
    {
        var space = rules.GetValueOrDefault(ns);
        if (id is null)
        {
            return (space?.Visibility == Visibility.Private, [space]);
        }

        var own = rules.GetValueOrDefault($"{ns}/{id}");
        return own is { Visibility: Visibility.Public or Visibility.Private }
            ? (own.Visibility == Visibility.Private, [own])
            : (space?.Visibility == Visibility.Private, [space, own]);
    }

    /// <summary>
    /// Whether MCP review applies to an audience: the target is public, or private but shared with an AD group, which
    /// can reach as many people as public does.
    /// </summary>
    public static bool NeedsReview(IReadOnlyDictionary<string, Rule> rules, string ns, string? id)
    {
        var (isPrivate, lists) = Effective(rules, ns, id);
        return !isPrivate || lists.Any(rule => rule is not null && rule.Groups.Length > 0);
    }

    /// <summary>Who can see it, in words for the admin review queue.</summary>
    public static string Audience(IReadOnlyDictionary<string, Rule> rules, string ns, string? id)
    {
        var (isPrivate, lists) = Effective(rules, ns, id);
        if (!isPrivate)
        {
            return "Everyone";
        }

        static string Count(int count, string one, string many) => count == 1 ? $"1 {one}" : $"{count} {many}";
        var present = lists.OfType<Rule>().ToArray();
        var parts = new[]
        {
            (Count: present.Sum(rule => rule.UserIds.Length), One: "person", Many: "people"),
            (Count: present.Sum(rule => rule.Teams.Length), One: "team", Many: "teams"),
            (Count: present.Sum(rule => rule.Groups.Length), One: "AD group", Many: "AD groups"),
        }
            .Where(part => part.Count > 0)
            .Select(part => Count(part.Count, part.One, part.Many))
            .ToArray();
        return parts.Length == 0 ? "Private: its team only" : "Private: " + string.Join(", ", parts);
    }

    /// <summary>Sets a package's own visibility as part of a publish; the caller saves.</summary>
    public async Task ApplyVisibilityAsync(string target, Visibility visibility, string account, DateTime now, CancellationToken cancellationToken)
    {
        var rule = await db.AccessRules.FindAsync([target], cancellationToken);
        if (rule is null)
        {
            if (visibility == Visibility.Inherit)
            {
                return;
            }

            rule = db.AccessRules.Add(new AccessRule { Target = target, UpdatedBy = account }).Entity;
        }

        rule.Visibility = visibility;
        rule.UpdatedBy = account;
        rule.UpdatedAt = now;
        db.Audit(account, "access.set", target, $"visibility {visibility.ToString().ToLowerInvariant()} on publish", now);
        _rules = null;
        _viewer = null;
    }

    /// <summary>The package and the version the caller installs; 404 when they may not see it.</summary>
    public async Task<(Package Package, PackageVersion? Live)> VisiblePackageAsync(MarketplaceIdentity identity, string ns, string packageId, CancellationToken cancellationToken)
    {
        var package = await db.Packages.AsNoTracking().Include(candidate => candidate.Versions)
            .SingleOrDefaultAsync(candidate => candidate.Namespace == ns && candidate.PackageId == packageId, cancellationToken);
        if (package is null)
        {
            throw ProblemException.NotFound($"The package {ns}/{packageId}");
        }

        var viewer = await ViewerAsync(identity, cancellationToken);
        var live = viewer.Live(package);
        return live is not null || identity.Insider(ns) ? (package, live) : throw ProblemException.NotFound($"The package {ns}/{packageId}");
    }

    /// <summary>
    /// Every package with its versions that are not withdrawn, for decisions over the whole marketplace (catalog,
    /// bundles, events). Loaded once per request, without manifests and readmes, which the catalog never needs.
    /// </summary>
    public async Task<List<Package>> AllPackagesAsync(CancellationToken cancellationToken) =>
        _packages ??= await db.Packages.AsNoTracking()
            .OrderBy(package => package.Namespace).ThenBy(package => package.PackageId)
            .Select(package => new Package
            {
                Id = package.Id,
                Namespace = package.Namespace,
                PackageId = package.PackageId,
                Name = package.Name,
                Description = package.Description,
                Tags = package.Tags,
                CreatedAt = package.CreatedAt,
                UpdatedAt = package.UpdatedAt,
                RevokedAt = package.RevokedAt,
                RevokedBy = package.RevokedBy,
                RevokedByAdmin = package.RevokedByAdmin,
                ManagedByGit = package.ManagedByGit,
                DeprecatedAt = package.DeprecatedAt,
                DeprecatedReplacedBy = package.DeprecatedReplacedBy,
                DeprecationMessage = package.DeprecationMessage,
                Versions = package.Versions.Where(version => !version.Yanked).Select(version => new PackageVersion
                {
                    Id = version.Id,
                    PackageId = version.PackageId,
                    Version = version.Version,
                    StoragePath = version.StoragePath,
                    ArchiveDigest = version.ArchiveDigest,
                    SizeBytes = version.SizeBytes,
                    ManifestJson = "{}",
                    ComponentKinds = version.ComponentKinds,
                    Tags = version.Tags,
                    PublishedBy = version.PublishedBy,
                    PublishedAt = version.PublishedAt,
                    Changelog = version.Changelog,
                    McpServersJson = version.McpServersJson,
                    SkillsJson = version.SkillsJson,
                    McpApproval = version.McpApproval,
                    SourceRepoUrl = version.SourceRepoUrl,
                    SourceBranch = version.SourceBranch,
                    SourcePath = version.SourcePath,
                    SourceCommit = version.SourceCommit,
                    ManagedByGit = version.ManagedByGit,
                }).ToList(),
            })
            .ToListAsync(cancellationToken);

    /// <summary>Canonical ids of the packages the caller may install now.</summary>
    public async Task<HashSet<string>> VisibleIdsAsync(MarketplaceIdentity identity, CancellationToken cancellationToken)
    {
        var viewer = await ViewerAsync(identity, cancellationToken);
        return (await AllPackagesAsync(cancellationToken)).Where(package => viewer.Live(package) is not null).Select(package => package.CanonicalId).ToHashSet(StringComparer.Ordinal);
    }

    public async Task<ShareView> GetAsync(MarketplaceIdentity identity, string ns, string? id, CancellationToken cancellationToken)
    {
        var target = Target(identity, ns, id);
        var rules = await RulesAsync(cancellationToken);
        var rule = rules.GetValueOrDefault(target);
        var ids = rule?.UserIds ?? [];
        var people = await db.Users.AsNoTracking().Where(user => ids.Contains(user.Id)).OrderBy(user => user.DisplayName).Select(user => new PersonView(user.Account, user.DisplayName)).ToArrayAsync(cancellationToken);
        var teamIds = rule?.Teams ?? [];
        var teams = await db.Publishers.AsNoTracking()
            .Where(publisher => teamIds.Contains(publisher.Namespace))
            .ToDictionaryAsync(publisher => publisher.Namespace, publisher => publisher.DisplayName, StringComparer.Ordinal, cancellationToken);
        return new ShareView(
            target,
            rule?.Visibility ?? (id is null ? Visibility.Public : Visibility.Inherit),
            Effective(rules, ns, id).Private ? Visibility.Private : Visibility.Public,
            people,
            teamIds.Select(team => new TeamRef(team, teams.GetValueOrDefault(team) ?? team)).ToArray(),
            rule?.Groups ?? []);
    }

    /// <summary>Replaces a target's visibility and share lists.</summary>
    public async Task<ShareView> SetAsync(MarketplaceIdentity identity, string ns, string? id, ShareRequest request, CancellationToken cancellationToken)
    {
        var target = Target(identity, ns, id);
        await CheckMaySetAsync(identity, ns, cancellationToken);
        if (id is not null && !await ExistsAsync(ns, id, cancellationToken))
        {
            throw ProblemException.NotFound(target);
        }

        var accounts = Clean(request.Users, "users");
        var teams = Clean(request.Teams, "teams");
        var groups = Clean(request.Groups, "groups");
        if (accounts.Length + teams.Length + groups.Length > MaxEntries)
        {
            throw new ProblemException(422, $"A share list holds at most {MaxEntries} entries.");
        }

        var known = await db.Publishers.AsNoTracking()
            .Where(candidate => teams.Contains(candidate.Namespace) && candidate.Kind == PublisherKind.Team)
            .Select(candidate => candidate.Namespace)
            .ToListAsync(cancellationToken);
        if (teams.Except(known, StringComparer.Ordinal).ToArray() is { Length: > 0 } unknown)
        {
            throw new ProblemException(422, $"There is no team called {string.Join(", ", unknown)}.");
        }

        var userIds = new List<int>(accounts.Length);
        foreach (var account in accounts)
        {
            userIds.Add((await users.NameAsync(account, cancellationToken)).Id);
        }

        userIds = userIds.Distinct().ToList();
        var empty = userIds.Count + teams.Length + groups.Length == 0;
        var visibility = request.Visibility ?? (!empty ? Visibility.Private : id is null ? Visibility.Public : Visibility.Inherit);
        if (id is null && visibility == Visibility.Inherit)
        {
            throw new ProblemException(422, "A namespace is public or private.");
        }

        var now = timeProvider.GetUtcNow().UtcDateTime;
        var rule = await db.AccessRules.Include(candidate => candidate.Users).SingleOrDefaultAsync(candidate => candidate.Target == target, cancellationToken);
        var before = rule?.Users.Select(user => user.UserId).ToArray() ?? [];
        if (empty && visibility == (id is null ? Visibility.Public : Visibility.Inherit))
        {
            if (rule is not null)
            {
                db.AccessRules.Remove(rule);
            }
        }
        else
        {
            if (rule is null)
            {
                rule = new AccessRule { Target = target, UpdatedBy = identity.Account };
                db.AccessRules.Add(rule);
            }

            rule.Visibility = visibility;
            rule.Users.RemoveAll(user => !userIds.Contains(user.UserId));
            rule.Users.AddRange(userIds.Where(user => !before.Contains(user)).Select(user => new AccessRuleUser { Target = target, UserId = user }));
            rule.Teams = teams;
            rule.Groups = groups;
            rule.UpdatedBy = identity.Account;
            rule.UpdatedAt = now;
        }

        db.Audit(identity.Account, "access.set", target, $"{visibility.ToString().ToLowerInvariant()}; {userIds.Count} people, {teams.Length} teams, {groups.Length} groups", now);
        var added = userIds.Where(user => !before.Contains(user)).ToArray();
        if (added.Length > 0 && visibility != Visibility.Public)
        {
            var (name, link) = await DescribeAsync(ns, id, cancellationToken);
            notifications.Notify(added, identity.UserId, "share.added", $"{identity.DisplayName} shared {name} with you.", link);
        }

        await db.SaveChangesAsync(cancellationToken);
        _rules = null;
        _viewer = null;
        return await GetAsync(identity, ns, id, cancellationToken);
    }

    /// <summary>A space, package, or bundle's name and portal path, for notifications.</summary>
    private async Task<(string Name, string? Link)> DescribeAsync(string ns, string? id, CancellationToken cancellationToken)
    {
        if (id is null)
        {
            return ((await db.Publishers.AsNoTracking().SingleOrDefaultAsync(publisher => publisher.Namespace == ns, cancellationToken))?.DisplayName is { Length: > 0 } space ? space : ns, null);
        }

        var package = await db.Packages.AsNoTracking().Where(candidate => candidate.Namespace == ns && candidate.PackageId == id).Select(candidate => candidate.Name).SingleOrDefaultAsync(cancellationToken);
        return package is not null
            ? (package, $"/p/{ns}/{id}")
            : ((await db.Bundles.AsNoTracking().Where(bundle => bundle.Namespace == ns && bundle.BundleId == id).Select(bundle => bundle.Name).SingleOrDefaultAsync(cancellationToken)) ?? id, $"/b/{ns}/{id}");
    }

    /// <summary>A team's space is its owners' to share.</summary>
    private async Task CheckMaySetAsync(MarketplaceIdentity identity, string ns, CancellationToken cancellationToken)
    {
        var publisher = await db.Publishers.AsNoTracking().SingleOrDefaultAsync(candidate => candidate.Namespace == ns, cancellationToken);
        if (publisher?.Kind == PublisherKind.Team && !identity.IsTeamOwner(ns))
        {
            throw new ProblemException(403, $"Only the team's owners can change who sees {publisher.DisplayName}.");
        }
    }

    public static (string Namespace, string? Id) Split(string target) =>
        target.IndexOf('/') is var slash and >= 0 ? (target[..slash], target[(slash + 1)..]) : (target, null);

    /// <summary>A package or a bundle; the two share one id space per namespace.</summary>
    private async Task<bool> ExistsAsync(string ns, string id, CancellationToken cancellationToken) =>
        await db.Packages.AnyAsync(package => package.Namespace == ns && package.PackageId == id, cancellationToken)
        || await db.Bundles.AnyAsync(bundle => bundle.Namespace == ns && bundle.BundleId == id, cancellationToken);

    /// <summary>Validates the route and checks the caller publishes there; the lists themselves reveal who has access.</summary>
    private static string Target(MarketplaceIdentity identity, string ns, string? id)
    {
        if (!IdentityResolver.SourceIdPattern().IsMatch(ns))
        {
            throw new ProblemException(422, $"{ns} is not a valid namespace.");
        }

        if (id is not null && !PublishService.PackageIdPattern().IsMatch(id))
        {
            throw new ProblemException(422, $"{id} is not a valid package or bundle id.");
        }

        if (!identity.Owns(ns))
        {
            throw ProblemException.NotOwner(identity.Account, ns);
        }

        return id is null ? ns : $"{ns}/{id}";
    }

    private static string[] Clean(string[]? entries, string field)
    {
        var cleaned = (entries ?? [])
            .Select(entry => entry?.Trim() ?? string.Empty)
            .Where(entry => entry.Length > 0)
            .Distinct(StringComparer.OrdinalIgnoreCase)
            .ToArray();
        if (cleaned.Any(entry => entry.Length > MaxEntryLength))
        {
            throw new ProblemException(422, $"Each entry in {field} is at most {MaxEntryLength} characters.");
        }

        return cleaned;
    }
}
