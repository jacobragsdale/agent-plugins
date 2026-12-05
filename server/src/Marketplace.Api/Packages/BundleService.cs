using Marketplace.Api.Access;
using Marketplace.Api.Auth;
using Marketplace.Api.Catalog;
using Marketplace.Api.Data;
using Microsoft.EntityFrameworkCore;

namespace Marketplace.Api.Packages;

/// <summary><see cref="GrantTeamItems"/>: whoever may see the bundle may also install its members from the bundle's own namespace.</summary>
public sealed record BundleRequest(string? Name, string? Description, string[]? Members, bool? GrantTeamItems = null);

/// <summary><see cref="Members"/> are the ones the caller can see; <see cref="HiddenMembers"/> counts the rest.</summary>
public sealed record BundleView(
    string Id,
    string Namespace,
    string BundleId,
    string Name,
    string Description,
    string[] Members,
    int HiddenMembers,
    CatalogPublisher Publisher,
    string Lane,
    DateTime UpdatedAt,
    string UpdatedBy,
    bool Owned,
    Visibility Visibility,
    Visibility Effective,
    bool GrantTeamItems);

/// <summary>A member someone the bundle reaches may not be able to install.</summary>
public sealed record AccessWarning(string Member, string Reason);

public sealed record AccessCheckView(AccessWarning[] Warnings);

/// <summary>
/// Named lists of live packages, from any namespace, that install together. A bundle has no archive and
/// no versions; its id shares its namespace's package id space, and its members follow their own access unless
/// the bundle grants its own namespace's items to its audience.
/// </summary>
public sealed class BundleService(MarketplaceDbContext db, AccessService access, PublishService publish, TimeProvider timeProvider)
{
    public const int MaxMembers = 50;
    public const string PrivateToAnotherTeam = "private to another team";
    public const string PrivateToThisTeam = "private to this team; turn on grantTeamItems to share it through the bundle";

    public async Task<BundleView> SaveAsync(MarketplaceIdentity identity, string ns, string bundleId, BundleRequest request, CancellationToken cancellationToken)
    {
        PublishService.CheckTarget(identity, ns, bundleId);
        var name = request.Name?.Trim() ?? string.Empty;
        if (name.Length is 0 or > 120)
        {
            throw new ProblemException(422, "A bundle's name is 1 to 120 characters.");
        }

        var description = request.Description?.Trim() ?? string.Empty;
        if (description.Length > 1024)
        {
            throw new ProblemException(422, "A bundle's description is at most 1,024 characters.");
        }

        var members = (request.Members ?? []).Select(member => member?.Trim() ?? string.Empty).Where(member => member.Length > 0).Distinct(StringComparer.Ordinal).ToArray();
        if (members.Length is 0 or > MaxMembers)
        {
            throw new ProblemException(422, $"A bundle has 1 to {MaxMembers} packages.");
        }

        var visible = await access.VisibleIdsAsync(identity, cancellationToken);
        if (members.Where(member => !visible.Contains(member)).ToArray() is { Length: > 0 } unknown)
        {
            throw new ProblemException(422, unknown.Length == 1
                ? $"{unknown[0]} is not a live package you can see."
                : $"{string.Join(", ", unknown)} are not live packages you can see.");
        }

        var now = timeProvider.GetUtcNow().UtcDateTime;
        await using var transaction = await db.Database.BeginTransactionAsync(cancellationToken);
        await db.LockNamespaceAsync(ns, cancellationToken);
        if (await db.Packages.AnyAsync(package => package.Namespace == ns && package.PackageId == bundleId, cancellationToken))
        {
            throw new ProblemException(409, $"{ns} already has a package called {bundleId}. Pick another name.");
        }

        await publish.ClaimPublisherAsync(identity, ns, now, cancellationToken);
        var bundle = await db.Bundles.FindAsync([ns, bundleId], cancellationToken);
        if (bundle is null)
        {
            bundle = db.Bundles.Add(new Bundle { Namespace = ns, BundleId = bundleId, Name = name, UpdatedBy = identity.Account, CreatedAt = now }).Entity;
        }

        bundle.Name = name;
        bundle.Description = description;
        bundle.Members = members;
        bundle.GrantTeamItems = request.GrantTeamItems ?? bundle.GrantTeamItems;
        bundle.UpdatedBy = identity.Account;
        bundle.UpdatedAt = now;
        db.Audit(identity.Account, "bundle.save", bundle.CanonicalId, $"{members.Length} packages{(bundle.GrantTeamItems ? ", grants team items" : string.Empty)}", now);
        await db.SaveChangesAsync(cancellationToken);
        await transaction.CommitAsync(cancellationToken);
        return await GetAsync(identity, ns, bundleId, cancellationToken);
    }

    public async Task<BundleView> GetAsync(MarketplaceIdentity identity, string ns, string bundleId, CancellationToken cancellationToken) =>
        (await ViewsAsync(identity, [await VisibleBundleAsync(identity, ns, bundleId, cancellationToken)], cancellationToken))[0];

    /// <summary>The bundle, when the caller may see it; 404 otherwise.</summary>
    public async Task<Bundle> VisibleBundleAsync(MarketplaceIdentity identity, string ns, string bundleId, CancellationToken cancellationToken)
    {
        var bundle = await db.Bundles.AsNoTracking().SingleOrDefaultAsync(candidate => candidate.Namespace == ns && candidate.BundleId == bundleId, cancellationToken);
        var viewer = await access.ViewerAsync(identity, cancellationToken);
        return bundle is not null && viewer.CanSeeBundle(bundle) ? bundle : throw ProblemException.NotFound($"The bundle {ns}/{bundleId}");
    }

    /// <summary>
    /// Which members the people a share list names could not install: those private to another team, and the bundle's
    /// own private items while it does not grant them. <paramref name="with"/> is the proposed list, comma-separated;
    /// without it, the bundle's current audience.
    /// </summary>
    public async Task<AccessCheckView> AccessCheckAsync(MarketplaceIdentity identity, string ns, string bundleId, string? with, CancellationToken cancellationToken)
    {
        var bundle = await VisibleBundleAsync(identity, ns, bundleId, cancellationToken);
        if (!identity.Owns(ns))
        {
            throw ProblemException.NotOwner(identity.Account, ns);
        }

        var rules = await access.RulesAsync(cancellationToken);
        var entries = (with ?? string.Empty).Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
        var broad = entries.Length == 0 && !AccessService.Effective(rules, ns, bundleId).Private;
        var warnings = new List<AccessWarning>();
        foreach (var member in bundle.Members)
        {
            var (memberNs, memberId) = AccessService.Split(member);
            var (isPrivate, lists) = AccessService.Effective(rules, memberNs, memberId);
            if (!isPrivate)
            {
                continue;
            }

            if (memberNs == ns)
            {
                if (!bundle.GrantTeamItems)
                {
                    warnings.Add(new AccessWarning(member, PrivateToThisTeam));
                }

                continue;
            }

            // Another team's private item reaches only the people on its own share list.
            var covered = !broad && entries.Length > 0 && entries.All(entry => lists.OfType<Rule>().Any(rule => rule.Teams.Contains(entry) || rule.Groups.Contains(entry, StringComparer.OrdinalIgnoreCase)));
            if (!covered)
            {
                warnings.Add(new AccessWarning(member, PrivateToAnotherTeam));
            }
        }

        return new AccessCheckView(warnings.ToArray());
    }

    public async Task DeleteAsync(MarketplaceIdentity identity, string ns, string bundleId, CancellationToken cancellationToken)
    {
        if (!identity.Owns(ns))
        {
            throw ProblemException.NotOwner(identity.Account, ns);
        }

        var bundle = await db.Bundles.FindAsync([ns, bundleId], cancellationToken) ?? throw ProblemException.NotFound($"The bundle {ns}/{bundleId}");
        var target = bundle.CanonicalId;
        db.Bundles.Remove(bundle);
        await db.AccessRules.Where(rule => rule.Target == target).ExecuteDeleteAsync(cancellationToken);
        db.Audit(identity.Account, "bundle.delete", target, null, timeProvider.GetUtcNow().UtcDateTime);
        await db.SaveChangesAsync(cancellationToken);
    }

    /// <summary>Bundles in the caller's namespaces.</summary>
    public async Task<BundleView[]> MineAsync(MarketplaceIdentity identity, CancellationToken cancellationToken)
    {
        var namespaces = identity.Namespaces.ToArray();
        var bundles = await db.Bundles.AsNoTracking().Where(bundle => namespaces.Contains(bundle.Namespace)).OrderBy(bundle => bundle.Namespace).ThenBy(bundle => bundle.BundleId).ToListAsync(cancellationToken);
        return await ViewsAsync(identity, bundles, cancellationToken);
    }

    private async Task<BundleView[]> ViewsAsync(MarketplaceIdentity identity, IReadOnlyList<Bundle> bundles, CancellationToken cancellationToken)
    {
        var rules = await access.RulesAsync(cancellationToken);
        var visible = await access.VisibleIdsAsync(identity, cancellationToken);
        var namespaces = bundles.Select(bundle => bundle.Namespace).Distinct().ToArray();
        var publishers = await CatalogService.PublishersAsync(db, namespaces, cancellationToken);
        return bundles.Select(bundle =>
        {
            var publisher = publishers.GetValueOrDefault(bundle.Namespace);
            var shown = bundle.Members.Where(visible.Contains).ToArray();
            return new BundleView(
                bundle.CanonicalId,
                bundle.Namespace,
                bundle.BundleId,
                bundle.Name,
                bundle.Description,
                shown,
                bundle.Members.Length - shown.Length,
                CatalogService.PublisherOf(bundle.Namespace, publisher),
                IdentityResolver.Lane(bundle.Namespace, publisher?.Publisher),
                bundle.UpdatedAt,
                bundle.UpdatedBy,
                identity.Owns(bundle.Namespace),
                rules.GetValueOrDefault(bundle.CanonicalId)?.Visibility ?? Visibility.Inherit,
                AccessService.Effective(rules, bundle.Namespace, bundle.BundleId).Private ? Visibility.Private : Visibility.Public,
                bundle.GrantTeamItems);
        }).ToArray();
    }
}
