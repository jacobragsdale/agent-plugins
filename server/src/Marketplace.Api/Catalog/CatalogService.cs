using System.Security.Cryptography;
using System.Text.Json;
using Marketplace.Api.Access;
using Marketplace.Api.Auth;
using Marketplace.Api.Configuration;
using Marketplace.Api.Data;
using Marketplace.Api.Events;
using Marketplace.Api.Packages;
using Marketplace.Api.Storage;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.Options;

namespace Marketplace.Api.Catalog;

public sealed record CatalogPublisher(string Account, string DisplayName);

/// <summary>A skill or MCP server in a package. <see cref="Kind"/> is <c>skill</c> or <c>mcp</c>; <see cref="Transport"/> is set for MCP servers.</summary>
public sealed record CatalogComponent(string Kind, string Name, string? Description, string? Transport);

public sealed record CatalogProvenance(string? SourceRepoUrl, string? SourceBranch, string? SourcePath, string? SourceCommit, bool ManagedByGit);

/// <summary>
/// One package as the V2 catalog lists it, at the version the caller installs. <see cref="Kind"/> is <c>skill</c>,
/// <c>mcp</c>, or <c>mixed</c>; <see cref="Installs"/> counts people who ever installed it and
/// <see cref="ActiveUsers"/> people whose PC reported it in the last 30 days.
/// </summary>
public sealed record CatalogPackage(
    string Id,
    string Namespace,
    string PackageId,
    string Kind,
    string Name,
    string Description,
    string Version,
    string ArchiveDigest,
    string ArchiveUrl,
    string[] Tags,
    CatalogPublisher Publisher,
    string? TeamName,
    CatalogComponent[] Components,
    McpServerFacts[] McpServers,
    string? TrustTier,
    CatalogProvenance? Provenance,
    Deprecation? Deprecated,
    int Installs,
    int ActiveUsers,
    DateTime PublishedAt,
    bool Restricted,
    bool SharedWithYou,
    bool HasScripts = false);

public sealed record Composition(int Skills, int McpServers);

public sealed record CatalogBundle(
    string Id,
    string Namespace,
    string BundleId,
    string Name,
    string Description,
    string[] Members,
    Composition Composition,
    bool Restricted,
    bool SharedWithYou,
    DateTime UpdatedAt);

public sealed record StarterKit(string Namespace, string TeamName, string Bundle);

/// <summary>
/// <see cref="Revoked"/>: pulled packages the caller could see or last reported installed, for clients to uninstall.
/// <see cref="GeneratedAt"/> is when the listed content last changed.
/// </summary>
public sealed record CatalogDocument(
    DateTime GeneratedAt,
    IReadOnlyList<CatalogPackage> Packages,
    IReadOnlyList<CatalogBundle> Bundles,
    IReadOnlyList<StarterKit> StarterKits,
    string? OnboardingBundle,
    IReadOnlyList<string> Revoked);

/// <summary>The catalog document as served: its bytes and their strong validator.</summary>
public sealed record CatalogBytes(byte[] Bytes, string Digest);

/// <summary><see cref="Approval"/> is <c>approved</c>, <c>pending</c>, <c>rejected</c>, or <c>not-required</c>; <see cref="ReviewNote"/> shows to the package's publishers.</summary>
public sealed record VersionView(
    string Version,
    DateTime PublishedAt,
    string Approval,
    bool Yanked,
    string ArchiveDigest,
    long SizeBytes,
    string PublishedBy,
    string? Changelog,
    string? TrustTier,
    bool Purged,
    string? ReviewNote,
    CatalogProvenance? Provenance);

public sealed record FeedbackSummary(int Open, int Resolved);

/// <summary>
/// A package page: the catalog entry fields at the version the caller installs (the newest for its publishers when
/// nothing is live), every version the caller may see, open and resolved feedback, and the first skill's SKILL.md.
/// </summary>
public sealed record PackageDetail(
    string Id,
    string Namespace,
    string PackageId,
    string Kind,
    string Name,
    string Description,
    string? Version,
    string? ArchiveDigest,
    string? ArchiveUrl,
    string[] Tags,
    CatalogPublisher Publisher,
    string? TeamName,
    CatalogComponent[] Components,
    McpServerFacts[] McpServers,
    string? TrustTier,
    CatalogProvenance? Provenance,
    Deprecation? Deprecated,
    int Installs,
    int ActiveUsers,
    DateTime? PublishedAt,
    bool Restricted,
    bool SharedWithYou,
    VersionView[] Versions,
    FeedbackSummary Feedback,
    string? Readme,
    string Lane,
    bool Owned,
    bool ManagedByGit,
    Visibility Visibility,
    Visibility Effective,
    bool Revoked,
    bool RevokedByAdmin,
    DateTime CreatedAt,
    bool HasScripts = false);

/// <summary>A namespace's row and, for a personal one, its owner.</summary>
public sealed record PublisherInfo(Publisher Publisher, string? OwnerAccount);

public sealed class CatalogService(
    MarketplaceDbContext db,
    AccessService access,
    EventsService events,
    IArtifactStore store,
    IOptions<McpOptions> mcp,
    IOptions<CatalogOptions> catalogOptions,
    IOptions<Microsoft.AspNetCore.Http.Json.JsonOptions> json)
{
    /// <summary>The V2 catalog for the caller, serialized once so its ETag is the hash of exactly what is sent.</summary>
    public async Task<CatalogBytes> CatalogBytesAsync(MarketplaceIdentity identity, CancellationToken cancellationToken)
    {
        var bytes = JsonSerializer.SerializeToUtf8Bytes(await CatalogAsync(identity, cancellationToken), json.Value.SerializerOptions);
        return new CatalogBytes(bytes, Convert.ToHexStringLower(SHA256.HashData(bytes)));
    }

    public async Task<CatalogDocument> CatalogAsync(MarketplaceIdentity identity, CancellationToken cancellationToken)
    {
        var packages = await access.AllPackagesAsync(cancellationToken);
        var viewer = await access.ViewerAsync(identity, cancellationToken);
        var publishers = await PublishersAsync(db, null, cancellationToken);
        var counts = await events.CountsAsync(cancellationToken);
        var entries = new List<CatalogPackage>(packages.Count);
        var facts = new Dictionary<string, (int Skills, int Servers)>(StringComparer.Ordinal);
        foreach (var package in packages)
        {
            if (viewer.Live(package) is not { } live)
            {
                continue;
            }

            var entry = Entry(package, live, viewer, publishers.GetValueOrDefault(package.Namespace), counts.GetValueOrDefault(package.CanonicalId));
            entries.Add(entry);
            facts[entry.Id] = (entry.Components.Count(component => component.Kind == "skill"), entry.McpServers.Length);
        }

        var bundles = (await db.Bundles.AsNoTracking().OrderBy(bundle => bundle.Namespace).ThenBy(bundle => bundle.BundleId).ToListAsync(cancellationToken))
            .Where(viewer.CanSeeBundle)
            .Select(bundle => (bundle, members: bundle.Members.Where(facts.ContainsKey).ToArray()))
            .Where(pair => pair.members.Length > 0)
            .Select(pair => new CatalogBundle(
                pair.bundle.CanonicalId,
                pair.bundle.Namespace,
                pair.bundle.BundleId,
                pair.bundle.Name,
                pair.bundle.Description,
                pair.members,
                new Composition(pair.members.Sum(member => facts[member].Skills), pair.members.Sum(member => facts[member].Servers)),
                AccessService.Effective(viewer.Rules, pair.bundle.Namespace, pair.bundle.BundleId).Private,
                viewer.SharedWithYou(pair.bundle.Namespace, pair.bundle.BundleId),
                pair.bundle.UpdatedAt))
            .ToList();
        var listed = bundles.Select(bundle => bundle.Id).ToHashSet(StringComparer.Ordinal);
        var starterKits = identity.Teams
            .Select(team => (team, publisher: publishers.GetValueOrDefault(team.Namespace)?.Publisher))
            .Where(pair => pair.publisher?.StarterKitNamespace is not null && listed.Contains($"{pair.publisher.StarterKitNamespace}/{pair.publisher.StarterKitBundleId}"))
            .Select(pair => new StarterKit(pair.team.Namespace, pair.team.DisplayName, $"{pair.publisher!.StarterKitNamespace}/{pair.publisher.StarterKitBundleId}"))
            .ToList();
        var onboarding = catalogOptions.Value.OnboardingBundle is { Length: > 0 } wanted && listed.Contains(wanted) ? wanted : null;
        var changed = packages.SelectMany(package => package.Versions.Select(version => version.PublishedAt).Append(package.UpdatedAt).Append(package.CreatedAt).Append(package.RevokedAt ?? default))
            .Concat(bundles.Select(bundle => bundle.UpdatedAt))
            .DefaultIfEmpty()
            .Max();
        return new CatalogDocument(DateTime.SpecifyKind(changed, DateTimeKind.Utc), entries, bundles, starterKits, onboarding, await RevokedAsync(identity, packages, viewer, cancellationToken));
    }

    /// <summary>A package page; 404 when the caller may not see the package.</summary>
    public async Task<PackageDetail> DetailAsync(MarketplaceIdentity identity, string ns, string packageId, CancellationToken cancellationToken)
    {
        var (package, live) = await access.VisiblePackageAsync(identity, ns, packageId, cancellationToken);
        var viewer = await access.ViewerAsync(identity, cancellationToken);
        var publisher = (await PublishersAsync(db, [ns], cancellationToken)).GetValueOrDefault(ns);
        var counts = (await events.CountsAsync(cancellationToken)).GetValueOrDefault(package.CanonicalId);
        var insider = identity.Insider(ns);
        var shown = live ?? package.Versions.Where(version => version.PurgedAt is null).MaxBy(version => SemVer.Parse(version.Version));
        var reviewed = live is not null && live.McpApproval is McpApproval.NotRequired or McpApproval.Approved;
        var versions = package.Versions
            .Where(version => insider || (!version.Yanked && version.PurgedAt is null && SemVer.Parse(version.Version).CompareTo(SemVer.Parse(live!.Version)) <= 0
                && (!reviewed || version.McpApproval is McpApproval.NotRequired or McpApproval.Approved)))
            .OrderByDescending(version => SemVer.Parse(version.Version))
            .Select(version => new VersionView(
                version.Version,
                version.PublishedAt,
                PublishService.ApprovalText(version.McpApproval),
                version.Yanked,
                version.ArchiveDigest,
                version.SizeBytes,
                version.PublishedBy,
                version.Changelog,
                TrustTiers.Of(McpServerFacts.FromJson(version.McpServersJson), mcp.Value),
                version.PurgedAt is not null,
                insider ? version.McpReviewNote : null,
                Provenance(version, version.ManagedByGit)))
            .ToArray();
        var entry = shown is null ? null : Entry(package, shown, viewer, publisher, counts);
        var feedback = await db.Feedback.AsNoTracking().Where(item => item.PackageId == package.Id)
            .GroupBy(item => item.Status)
            .Select(group => new { Status = group.Key, Count = group.Count() })
            .ToListAsync(cancellationToken);
        var rule = viewer.Rules.GetValueOrDefault(package.CanonicalId);
        return new PackageDetail(
            package.CanonicalId,
            ns,
            packageId,
            entry?.Kind ?? "skill",
            package.Name,
            package.Description,
            entry?.Version,
            entry?.ArchiveDigest,
            entry?.ArchiveUrl,
            package.Tags,
            entry?.Publisher ?? PublisherOf(ns, publisher),
            entry?.TeamName ?? TeamName(ns, publisher),
            entry?.Components ?? [],
            entry?.McpServers ?? [],
            entry?.TrustTier,
            entry?.Provenance,
            Deprecated(package),
            counts.Installs,
            counts.ActiveUsers,
            entry?.PublishedAt,
            AccessService.Effective(viewer.Rules, ns, packageId).Private,
            viewer.SharedWithYou(ns, packageId),
            versions,
            new FeedbackSummary(feedback.Where(group => group.Status == FeedbackStatus.Open).Sum(group => group.Count), feedback.Where(group => group.Status == FeedbackStatus.Resolved).Sum(group => group.Count)),
            shown is null ? null : await ReadmeAsync(shown, cancellationToken),
            IdentityResolver.Lane(ns, publisher?.Publisher),
            identity.Owns(ns),
            package.ManagedByGit,
            rule?.Visibility ?? Visibility.Inherit,
            AccessService.Effective(viewer.Rules, ns, packageId).Private ? Visibility.Private : Visibility.Public,
            package.RevokedAt is not null,
            package.RevokedByAdmin,
            package.CreatedAt,
            entry?.HasScripts ?? false);
    }

    /// <summary>The first skill's SKILL.md, read from the archive once for versions published before it was stored.</summary>
    private async Task<string?> ReadmeAsync(PackageVersion version, CancellationToken cancellationToken)
    {
        if (version.Readme is not null || version.PurgedAt is not null || SkillFacts.FromJson(version.SkillsJson).FirstOrDefault()?.Path is not { } path)
        {
            return version.Readme;
        }

        var text = ArchiveInspector.ReadEntry(await store.GetAsync(version.StoragePath, cancellationToken), path.TrimEnd('/') + "/SKILL.md") ?? string.Empty;
        text = text.Length <= PublishService.MaxReadme ? text : text[..PublishService.MaxReadme];
        await db.PackageVersions.Where(candidate => candidate.Id == version.Id).ExecuteUpdateAsync(setters => setters.SetProperty(candidate => candidate.Readme, text), cancellationToken);
        return text;
    }

    private CatalogPackage Entry(Package package, PackageVersion live, Viewer viewer, PublisherInfo? publisher, (int Installs, int ActiveUsers) counts)
    {
        var skills = SkillFacts.FromJson(live.SkillsJson);
        var servers = McpServerFacts.FromJson(live.McpServersJson);
        return new CatalogPackage(
            package.CanonicalId,
            package.Namespace,
            package.PackageId,
            KindOf(skills.Length > 0 || (servers.Length == 0 && live.ComponentKinds.Contains("skill")), servers.Length > 0),
            package.Name,
            package.Description,
            live.Version,
            live.ArchiveDigest,
            $"/api/v2/packages/{package.Namespace}/{package.PackageId}/versions/{live.Version}/archive",
            package.Tags,
            PublisherOf(package.Namespace, publisher),
            TeamName(package.Namespace, publisher),
            [
                .. skills.Select(skill => new CatalogComponent("skill", skill.Name, skill.Description, null)),
                .. servers.Select(server => new CatalogComponent("mcp", server.Name, null, server.Transport)),
            ],
            servers,
            TrustTiers.Of(servers, mcp.Value),
            Provenance(live, package.ManagedByGit),
            Deprecated(package),
            counts.Installs,
            counts.ActiveUsers,
            live.PublishedAt,
            AccessService.Effective(viewer.Rules, package.Namespace, package.PackageId).Private,
            viewer.SharedWithYou(package.Namespace, package.PackageId),
            skills.Any(skill => skill.HasScripts));
    }

    /// <summary>
    /// Revoked packages the caller could see or one of their PCs reported installed, and ids an admin deleted that
    /// the caller installed. Clients uninstall them.
    /// </summary>
    private async Task<List<string>> RevokedAsync(MarketplaceIdentity identity, List<Package> packages, Viewer viewer, CancellationToken cancellationToken)
    {
        if (identity.UserId is not { } userId)
        {
            return packages.Where(package => package.RevokedAt is not null && viewer.CanSee(package.Namespace, package.PackageId)).Select(package => package.CanonicalId).ToList();
        }

        var installed = (await db.Heartbeats.AsNoTracking().Where(heartbeat => heartbeat.UserId == userId).Select(heartbeat => heartbeat.Installed).ToListAsync(cancellationToken))
            .SelectMany(ids => ids)
            .ToHashSet(StringComparer.Ordinal);
        // Owners delete only what nobody installed, so an install of an id that is gone means an admin deleted it.
        var ids = packages.Select(package => package.CanonicalId).ToHashSet(StringComparer.Ordinal);
        var deleted = (await db.Events.AsNoTracking()
                .Where(item => item.UserId == userId && item.Kind == "install")
                .Select(item => item.PackageId!)
                .Distinct()
                .ToListAsync(cancellationToken))
            .Where(id => !ids.Contains(id));
        return packages
            .Where(package => package.RevokedAt is not null && (installed.Contains(package.CanonicalId) || viewer.CanSee(package.Namespace, package.PackageId)))
            .Select(package => package.CanonicalId)
            .Concat(deleted)
            .Order(StringComparer.Ordinal)
            .ToList();
    }

    public static string KindOf(bool skills, bool servers) => skills && servers ? "mixed" : servers ? "mcp" : "skill";

    private static CatalogProvenance? Provenance(PackageVersion version, bool managedByGit) =>
        version.SourceRepoUrl is null ? null : new CatalogProvenance(version.SourceRepoUrl, version.SourceBranch, version.SourcePath, version.SourceCommit, managedByGit);

    private static Deprecation? Deprecated(Package package) =>
        package.DeprecatedAt is null ? null : new Deprecation(package.DeprecatedReplacedBy, package.DeprecationMessage);

    /// <summary>Who publishes in a namespace: a person's account and name, or the team or official namespace itself.</summary>
    public static CatalogPublisher PublisherOf(string ns, PublisherInfo? publisher) =>
        new(publisher?.OwnerAccount ?? ns, publisher?.Publisher.DisplayName ?? ns);

    private static string? TeamName(string ns, PublisherInfo? publisher) =>
        publisher?.Publisher.Kind is PublisherKind.Team or PublisherKind.Official ? publisher.Publisher.DisplayName : null;

    /// <summary>Publisher rows with their owners' accounts, for <paramref name="namespaces"/> or every namespace.</summary>
    public static async Task<Dictionary<string, PublisherInfo>> PublishersAsync(MarketplaceDbContext db, string[]? namespaces, CancellationToken cancellationToken)
    {
        var query = db.Publishers.AsNoTracking();
        if (namespaces is not null)
        {
            query = query.Where(publisher => namespaces.Contains(publisher.Namespace));
        }

        return await query
            .Select(publisher => new PublisherInfo(publisher, publisher.Owner == null ? null : publisher.Owner.Account))
            .ToDictionaryAsync(info => info.Publisher.Namespace, StringComparer.Ordinal, cancellationToken);
    }
}
