using System.Security.Cryptography;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using Marketplace.Api.Access;
using Marketplace.Api.Auth;
using Marketplace.Api.Configuration;
using Marketplace.Api.Data;
using Marketplace.Api.Events;
using Marketplace.Api.Notifications;
using Marketplace.Api.Storage;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.Options;

namespace Marketplace.Api.Packages;

/// <summary>Where a version came from when CI published it from a Git repository.</summary>
public sealed record Provenance(string? SourceRepoUrl, string? SourceBranch, string? SourcePath, string? SourceCommit);

/// <summary>
/// <see cref="Visibility"/>, when given, becomes the package's own rule in the same transaction. <see cref="Provenance"/>
/// is set only by <c>publish-repo</c>, which makes the package Git-managed.
/// </summary>
public sealed record PublishRequest(
    string Namespace,
    string PackageId,
    string Version,
    string[] Tags,
    string? Changelog,
    ReadOnlyMemory<byte> Archive,
    Visibility? Visibility = null,
    Provenance? Provenance = null);

/// <summary>
/// A browser upload: files with their relative paths, or a zip. Anything without a manifest is
/// wrapped into one package.
/// </summary>
public sealed record UploadRequest(
    string Namespace,
    string PackageId,
    IReadOnlyList<(string Path, IFormFile File)> Files,
    byte[]? Archive,
    string? Name,
    string? Description);

/// <summary>
/// <see cref="Approval"/> is <c>not-required</c>, <c>pending</c>, <c>approved</c>, or <c>rejected</c>.
/// <see cref="WaitingForPublicReview"/>: audiences that need review keep the version before this one until an admin
/// approves its MCP servers. <see cref="Warnings"/> are sentences the publisher should read.
/// </summary>
public sealed record PublishedVersion(
    string Id,
    string Namespace,
    string PackageId,
    string Version,
    string ArchiveDigest,
    long SizeBytes,
    string PublishedBy,
    DateTime PublishedAt,
    string[] ComponentKinds,
    string[] Tags,
    string Approval,
    string? TrustTier,
    bool WaitingForPublicReview,
    string[] Warnings);

/// <summary><see cref="Created"/> is false for a retry that found the same version already published.</summary>
public sealed record CommitResult(PublishedVersion Version, bool Created);

/// <summary>A file of a dry run compared with the live version: <c>new</c>, <c>changed</c>, <c>removed</c>, or <c>same</c>.</summary>
public sealed record DryRunFile(string Path, string Status);

/// <summary>Everything a publish would do, checked and not stored.</summary>
public sealed record DryRunView(string Version, string[] ComponentKinds, long SizeBytes, string[] Tags, string Approval, string? TrustTier, string[] Warnings, DryRunFile[] Files);

/// <summary>A version whose MCP servers wait for an admin before audiences that need review get it.</summary>
public sealed record PublicReview(
    string Id,
    string Namespace,
    string PackageId,
    string Name,
    string Version,
    string? LiveVersion,
    string PublishedBy,
    DateTime PublishedAt,
    string? Changelog,
    string[] ComponentKinds,
    McpServerFacts[] McpServers,
    string? TrustTier,
    string Audience,
    int InstalledBase);

/// <summary>A source archive the validator accepted for one package, with what it said about it.</summary>
public sealed record CheckedArchive(InspectedPackage Package, JsonObject Manifest);

/// <summary>
/// Publishing, withdrawing, revoking, deprecating, and MCP review. Every publish is live at once for the package's
/// team and narrow audiences; audiences that need review get a version once its MCP servers need no review or an
/// admin approved them, and keep the version before it until then.
/// </summary>
public sealed partial class PublishService(
    MarketplaceDbContext db,
    IArtifactStore store,
    IPackageValidator validator,
    AccessService access,
    EventsService events,
    NotificationService notifications,
    IOptions<McpOptions> mcp,
    TimeProvider timeProvider,
    ILogger<PublishService> logger)
{
    public const int MaxTags = 10;
    public const int MaxReviewNote = 2048;
    public const int MaxUploadFiles = ArchiveInspector.MaxFiles;
    public const int MaxChangelog = 4096;
    public const int MaxTagLength = 32;
    public const int MaxReadme = 64 * 1024;
    public const string McpServerKind = "mcpServer";
    public const string AutoApprover = "auto: internal remote";

    /// <summary>Publishes a version. <paramref name="preChecked"/> is the archive's inspection when the caller already ran it.</summary>
    public async Task<CommitResult> PublishAsync(MarketplaceIdentity identity, PublishRequest request, CancellationToken cancellationToken, CheckedArchive? preChecked = null)
    {
        var (semver, tags, checkedArchive) = await CheckRequestAsync(identity, request, preChecked, cancellationToken);
        return (await CommitCoreAsync(identity, request, semver, tags, checkedArchive, dryRun: false, cancellationToken)).Result;
    }

    /// <summary>Runs every check a publish would and stores nothing.</summary>
    public async Task<DryRunView> DryRunAsync(MarketplaceIdentity identity, PublishRequest request, CancellationToken cancellationToken, CheckedArchive? preChecked = null)
    {
        var (semver, tags, checkedArchive) = await CheckRequestAsync(identity, request, preChecked, cancellationToken);
        var (result, previous) = await CommitCoreAsync(identity, request, semver, tags, checkedArchive, dryRun: true, cancellationToken);
        var proposed = ArchiveInspector.ReadFiles(request.Archive.ToArray());
        var live = previous is null ? [] : ArchiveInspector.ReadFiles(await store.GetAsync(previous.StoragePath, cancellationToken));
        var files = proposed
            .Select(file => new DryRunFile(file.Key, !live.TryGetValue(file.Key, out var current) ? "new" : current.AsSpan().SequenceEqual(file.Value) ? "same" : "changed"))
            .Concat(live.Keys.Where(path => !proposed.ContainsKey(path)).Select(path => new DryRunFile(path, "removed")))
            .OrderBy(file => file.Path, StringComparer.Ordinal)
            .ToArray();
        var version = result.Version;
        return new DryRunView(version.Version, version.ComponentKinds, request.Archive.Length, version.Tags, version.Approval, version.TrustTier, version.Warnings, files);
    }

    private async Task<(SemVer Semver, string[] Tags, CheckedArchive Checked)> CheckRequestAsync(MarketplaceIdentity identity, PublishRequest request, CheckedArchive? preChecked, CancellationToken cancellationToken)
    {
        CheckTarget(identity, request.Namespace, request.PackageId);
        var semver = ParseVersion(request.Version);
        var given = NormalizeTags(request.Tags);
        if (request.Changelog is { Length: > MaxChangelog } changelog)
        {
            throw new ProblemException(422, $"The changelog is at most {MaxChangelog:N0} characters; this one has {changelog.Length:N0}.");
        }

        var checkedArchive = preChecked ?? await CheckArchiveAsync(request.Namespace, request.PackageId, request.Archive, cancellationToken);
        return (semver, MergeTags(given, checkedArchive.Package.Tags), checkedArchive);
    }

    /// <summary>
    /// Checks a source zip for <c>ns/packageId</c> with one <c>validate-source inspect</c> call: it must pass, have no
    /// credentials in it, and name the namespace and package.
    /// </summary>
    public async Task<CheckedArchive> CheckArchiveAsync(string ns, string packageId, ReadOnlyMemory<byte> archive, CancellationToken cancellationToken)
    {
        var (prefix, hasManifest) = ArchiveInspector.Survey(archive);
        if (!hasManifest)
        {
            throw new ProblemException(422, $"The archive has no {ArchiveInspector.ManifestFile} at its root.");
        }

        var directory = Path.Combine(Path.GetTempPath(), "marketplace-inspect-" + Guid.NewGuid().ToString("N"));
        InspectReport report;
        try
        {
            ArchiveInspector.ExtractTo(archive, prefix, directory);
            report = await validator.InspectAsync(directory, cancellationToken);
        }
        finally
        {
            DeleteDirectory(directory);
        }

        if (!report.Accepted)
        {
            throw new ProblemException(422, "The package failed validation.", report.Problems);
        }

        if (report.SourceId != ns)
        {
            throw new ProblemException(422, $"agent-plugins.json declares source.id {report.SourceId}; the namespace is {ns}.");
        }

        if (report.Packages is not [var package])
        {
            throw new ProblemException(422, "A marketplace upload must contain exactly one package.");
        }

        if (package.PackageId != packageId)
        {
            throw new ProblemException(422, $"agent-plugins.json declares package {package.PackageId}; the request names {packageId}.");
        }

        return new CheckedArchive(package, ArchiveInspector.PackageManifest(archive));
    }

    /// <summary>The live version of <c>ns/packageId</c> when <paramref name="archive"/> holds exactly its files, else null.</summary>
    public async Task<string?> UnchangedVersionAsync(string ns, string packageId, byte[] archive, CancellationToken cancellationToken)
    {
        var package = await db.Packages.AsNoTracking()
            .Include(candidate => candidate.Versions)
            .SingleOrDefaultAsync(candidate => candidate.Namespace == ns && candidate.PackageId == packageId, cancellationToken);
        if (package is null || LatestVersion(package) is not { } live)
        {
            return null;
        }

        var proposed = ArchiveInspector.ReadFiles(archive);
        var current = ArchiveInspector.ReadFiles(await store.GetAsync(live.StoragePath, cancellationToken));
        return proposed.Count == current.Count && proposed.All(file => current.TryGetValue(file.Key, out var bytes) && bytes.AsSpan().SequenceEqual(file.Value))
            ? live.Version
            : null;
    }

    /// <summary>The version a new publish of <c>ns/packageId</c> takes: 1.0.0, or the patch after the highest ever used.</summary>
    public async Task<string> NextVersionAsync(string ns, string packageId, CancellationToken cancellationToken) =>
        NextPatch(await db.Packages.AsNoTracking()
            .Include(candidate => candidate.Versions)
            .SingleOrDefaultAsync(candidate => candidate.Namespace == ns && candidate.PackageId == packageId, cancellationToken)).ToString();

    /// <summary>
    /// The publish itself. A dry run does every step, then rolls the transaction back without storing the archive.
    /// Also returns the version that was newest before, for a dry run's comparison.
    /// </summary>
    private async Task<(CommitResult Result, PackageVersion? Previous)> CommitCoreAsync(
        MarketplaceIdentity identity,
        PublishRequest request,
        SemVer semver,
        string[] tags,
        CheckedArchive checkedArchive,
        bool dryRun,
        CancellationToken cancellationToken)
    {
        var (ns, packageId, archive) = (request.Namespace, request.PackageId, request.Archive);
        var now = timeProvider.GetUtcNow().UtcDateTime;
        var storagePath = $"{ns}/{packageId}/{semver}.zip";
        var digest = Convert.ToHexStringLower(SHA256.HashData(archive.Span));
        var fromGit = request.Provenance is not null;
        await using var transaction = await db.Database.BeginTransactionAsync(cancellationToken);
        await db.LockNamespaceAsync(ns, cancellationToken);

        var package = await db.Packages
            .Include(candidate => candidate.Versions)
            .SingleOrDefaultAsync(candidate => candidate.Namespace == ns && candidate.PackageId == packageId, cancellationToken);
        if (package?.Versions.SingleOrDefault(existing => existing.Version == semver.ToString()) is { } published)
        {
            // A retry of a publish that already went through, such as a CLI timeout after the server committed.
            if (!dryRun && published.ArchiveDigest == digest && published.PurgedAt is null)
            {
                return (new CommitResult(View(package, published, waiting: false, []), Created: false), null);
            }

            throw VersionConflict($"{ns}/{packageId} {semver} was already published, and version numbers are never reused (even after a withdrawal).", package);
        }

        if (package?.RevokedAt is not null)
        {
            throw new ProblemException(409, package.RevokedByAdmin
                ? "An admin removed this package from every PC. Ask the marketplace admins to restore it before publishing a new version."
                : "This package was removed from every PC. Restore it before publishing a new version.");
        }

        if (package is { ManagedByGit: true } && !fromGit)
        {
            throw new ProblemException(409, $"{package.Name} is published from Git, so it changes there. Edit the repository, or have an owner detach it from Git first.");
        }

        var previous = package is null ? null : LatestVersion(package);
        if (previous is not null && semver.CompareTo(SemVer.Parse(previous.Version)) < 0)
        {
            throw VersionConflict($"{ns}/{packageId} {semver} is lower than the live version {previous.Version}, so no PC would get it.", package!);
        }

        if (package is null && await db.Bundles.AnyAsync(bundle => bundle.Namespace == ns && bundle.BundleId == packageId, cancellationToken))
        {
            throw new ProblemException(409, $"{ns} already has a bundle called {packageId}. Pick another name.");
        }

        var publisher = await ClaimPublisherAsync(identity, ns, now, cancellationToken);
        var (storedPath, stored) = dryRun ? (storagePath, new StoredArtifact(storagePath, digest, archive.Length)) : await StoreAsync(storagePath, archive, $"{ns}/{packageId} {semver}", cancellationToken);
        var isNew = package is null;
        if (isNew)
        {
            // A freed id starts over: installs of a package an admin deleted under this id aren't this one's.
            var canonicalId = $"{ns}/{packageId}";
            await db.Events.Where(item => item.PackageId == canonicalId).ExecuteDeleteAsync(cancellationToken);
        }

        package ??= db.Packages.Add(new Package
        {
            Namespace = ns,
            PackageId = packageId,
            Name = packageId,
            Description = packageId,
            CreatedAt = now,
        }).Entity;

        var facts = checkedArchive.Package;
        var version = new PackageVersion
        {
            Package = package,
            Version = semver.ToString(),
            StoragePath = storedPath,
            ArchiveDigest = stored.Sha256,
            SizeBytes = stored.SizeBytes,
            ManifestJson = checkedArchive.Manifest.ToJsonString(),
            ComponentKinds = ComponentKinds(facts),
            Tags = tags,
            PublishedBy = identity.Account,
            PublishedAt = now,
            Changelog = request.Changelog is { Length: > 0 } text ? text : null,
            McpServersJson = McpServerFacts.ToJson(facts.McpServers),
            SkillsJson = SkillFacts.ToJson(facts.Skills),
            Readme = facts.Skills.FirstOrDefault()?.Path is { } skillPath ? Clip(ArchiveInspector.ReadEntry(archive.ToArray(), skillPath.TrimEnd('/') + "/SKILL.md"), MaxReadme) : null,
            SourceRepoUrl = Clip(request.Provenance?.SourceRepoUrl, 512),
            SourceBranch = Clip(request.Provenance?.SourceBranch, 256),
            SourcePath = Clip(request.Provenance?.SourcePath, 512),
            SourceCommit = Clip(request.Provenance?.SourceCommit, 64),
            ManagedByGit = fromGit,
        };
        Approve(identity, package, version, facts.McpServers, now);
        package.Versions.Add(version);
        package.ManagedByGit = fromGit;

        if (isNew || LatestVersion(package) == version)
        {
            ApplyListing(package, version, now);
            if (facts.Deprecated is { } deprecated)
            {
                package.DeprecatedAt ??= now;
                package.DeprecatedReplacedBy = Clip(deprecated.ReplacedBy, 81);
                package.DeprecationMessage = Clip(deprecated.Message, 1024);
            }
        }

        if (request.Visibility is { } chosen)
        {
            await access.ApplyVisibilityAsync(package.CanonicalId, chosen, identity.Account, now, cancellationToken);
        }

        publisher.LastPublishedAt = now;
        db.Audit(identity.Account, "publish", package.CanonicalId, fromGit ? $"{version.Version} from {version.SourceRepoUrl} {version.SourceCommit}" : version.Version, now);
        await db.SaveChangesAsync(cancellationToken);

        var rules = await access.RulesAsync(cancellationToken);
        var waiting = version.McpApproval == McpApproval.Pending && AccessService.NeedsReview(rules, ns, packageId);
        var reviewed = ReviewedVersion(package);
        string[] warnings = !waiting ? []
            : reviewed is not null && reviewed != version ? [$"Everyone outside the team keeps getting {package.Name} {reviewed.Version} until an admin approves the MCP servers in {version.Version}."]
            : [$"Only the team sees {package.Name} until an admin approves its MCP servers."];
        if (dryRun)
        {
            await transaction.RollbackAsync(cancellationToken);
            // The rolled-back rows are still tracked as saved; a publish later in this scope must not find them.
            db.ChangeTracker.Clear();
            return (new CommitResult(View(package, version, waiting, warnings), Created: true), previous);
        }

        await transaction.CommitAsync(cancellationToken);
        if (waiting)
        {
            notifications.Webhook($"{package.Name} {version.Version} ({package.CanonicalId}) has MCP servers waiting for an admin.", "/admin");
        }

        logger.LogInformation("{Account} published {Namespace}/{Package} {Version}.", identity.Account, ns, packageId, semver);
        return (new CommitResult(View(package, version, waiting, warnings), Created: true), previous);
    }

    /// <summary>
    /// Decides a new version's MCP review: nothing to review without servers; approved when an admin publishes it, when
    /// every server is an allowlisted internal remote one (<c>Mcp:AutoApproveInternalRemote</c>), or when an earlier
    /// approved version launches exactly the same; otherwise pending.
    /// </summary>
    private void Approve(MarketplaceIdentity identity, Package package, PackageVersion version, McpServerFacts[] servers, DateTime now)
    {
        if (servers.Length == 0)
        {
            version.McpApproval = McpApproval.NotRequired;
            return;
        }

        var spec = McpServerFacts.LaunchSpec(servers);
        var carried = package.Versions
            .Where(earlier => earlier.McpApproval == McpApproval.Approved && McpServerFacts.LaunchSpec(McpServerFacts.FromJson(earlier.McpServersJson)) == spec)
            .MaxBy(earlier => SemVer.Parse(earlier.Version));
        var (approval, by) = identity.IsAdmin ? (McpApproval.Approved, identity.Account)
            : mcp.Value.AutoApproveInternalRemote && TrustTiers.Of(servers, mcp.Value) == TrustTiers.InternalRemote ? (McpApproval.Approved, AutoApprover)
            : carried is not null ? (McpApproval.Approved, carried.McpReviewedBy)
            : (McpApproval.Pending, null);
        version.McpApproval = approval;
        version.McpReviewedBy = by;
        version.McpReviewedAt = approval == McpApproval.Approved ? now : null;
    }

    private PublishedVersion View(Package package, PackageVersion version, bool waiting, string[] warnings) =>
        new(package.CanonicalId, package.Namespace, package.PackageId, version.Version, version.ArchiveDigest, version.SizeBytes, version.PublishedBy, version.PublishedAt, version.ComponentKinds, version.Tags,
            ApprovalText(version.McpApproval), TrustTiers.Of(McpServerFacts.FromJson(version.McpServersJson), mcp.Value), waiting, warnings);

    public static string ApprovalText(McpApproval approval) => approval switch
    {
        McpApproval.NotRequired => "not-required",
        McpApproval.Pending => "pending",
        McpApproval.Approved => "approved",
        _ => "rejected",
    };

    private static ProblemException VersionConflict(string message, Package package)
    {
        var next = NextPatch(package).ToString();
        return new ProblemException(409, $"{message} Publish {next} or later.", extensions: new Dictionary<string, object?> { ["suggestedVersion"] = next });
    }

    /// <summary>
    /// Turns an upload into a publishable source zip. A zip with a manifest passes through; anything
    /// else goes through <c>validate-source stage</c>, the same wrapping the CLI does. The caller checks
    /// who may upload to the target.
    /// </summary>
    public async Task<byte[]> PrepareUploadAsync(UploadRequest upload, CancellationToken cancellationToken)
    {
        CheckIds(upload.Namespace, upload.PackageId);
        if (upload.Files.Count > MaxUploadFiles)
        {
            throw new ProblemException(422, $"An upload holds at most {MaxUploadFiles:N0} files; this one has {upload.Files.Count:N0}.");
        }

        var directory = Path.Combine(Path.GetTempPath(), "marketplace-upload-" + Guid.NewGuid().ToString("N"));
        var input = Path.Combine(directory, "input");
        try
        {
            if (upload.Archive is { } archive)
            {
                var (prefix, hasManifest) = ArchiveInspector.Survey(archive);
                if (hasManifest && upload.Files.Count == 0)
                {
                    return archive;
                }

                ArchiveInspector.ExtractTo(archive, prefix, input);
            }

            // A chosen folder arrives as folder/..., so strip a shared top directory.
            var strip = ArchiveInspector.RootPrefix(upload.Files.Select(file => file.Path).ToArray());
            var root = Path.GetFullPath(input) + Path.DirectorySeparatorChar;
            var written = new List<string>(upload.Files.Count);
            foreach (var (path, file) in upload.Files)
            {
                ArchiveInspector.SafePath(path);
                var target = Path.GetFullPath(Path.Combine(root, path[strip.Length..]));
                if (!target.StartsWith(root, StringComparison.Ordinal) || target.Length == root.Length)
                {
                    throw new ProblemException(422, $"{path} is not a file path inside the upload.");
                }

                Directory.CreateDirectory(Path.GetDirectoryName(target)!);
                await using var source = file.OpenReadStream();
                await using var destination = File.Create(target);
                await source.CopyToAsync(destination, cancellationToken);
                written.Add(target);
            }

            // One uploaded .json is an MCP document to wrap on its own.
            var stageInput = written is [var only] && upload.Archive is null && only.EndsWith(".json", StringComparison.OrdinalIgnoreCase) ? only : input;
            var output = Path.Combine(directory, "source.zip");
            await validator.StageAsync(new StagingRequest(stageInput, output, upload.Namespace, upload.PackageId, upload.Name, upload.Description), cancellationToken);
            return await File.ReadAllBytesAsync(output, cancellationToken);
        }
        finally
        {
            DeleteDirectory(directory);
        }
    }

    /// <summary>Versions whose MCP servers wait for an admin before audiences that need review get them, oldest first.</summary>
    public async Task<List<PublicReview>> PublicReviewsAsync(CancellationToken cancellationToken)
    {
        var packages = await db.Packages.AsNoTracking()
            .Include(package => package.Versions.Where(version => !version.Yanked))
            .Where(package => package.RevokedAt == null && package.Versions.Any(version => !version.Yanked && version.McpApproval == McpApproval.Pending))
            .ToListAsync(cancellationToken);
        var rules = await access.RulesAsync(cancellationToken);
        var counts = await events.CountsAsync(cancellationToken);
        return packages
            .Where(package => AccessService.NeedsReview(rules, package.Namespace, package.PackageId))
            .SelectMany(package => package.Versions.Where(version => version.McpApproval == McpApproval.Pending).Select(version => (package, version)))
            .Select(pair => new PublicReview(
                pair.package.CanonicalId,
                pair.package.Namespace,
                pair.package.PackageId,
                pair.package.Name,
                pair.version.Version,
                ReviewedVersion(pair.package)?.Version,
                pair.version.PublishedBy,
                pair.version.PublishedAt,
                pair.version.Changelog,
                pair.version.ComponentKinds,
                McpServerFacts.FromJson(pair.version.McpServersJson),
                TrustTiers.Of(McpServerFacts.FromJson(pair.version.McpServersJson), mcp.Value),
                AccessService.Audience(rules, pair.package.Namespace, pair.package.PackageId),
                counts.GetValueOrDefault(pair.package.CanonicalId).ActiveUsers))
            .OrderBy(review => review.PublishedAt)
            .ToList();
    }

    /// <summary>
    /// An admin approves one version's MCP servers, or rejects them with a note the publishers see. The approval
    /// covers that version only (and later ones that launch exactly the same).
    /// </summary>
    public async Task DecideAsync(MarketplaceIdentity identity, string ns, string packageId, string versionText, bool approve, string? note, CancellationToken cancellationToken)
    {
        note = string.IsNullOrWhiteSpace(note) ? null : note.Trim();
        if (!approve && note is null)
        {
            throw new ProblemException(422, "Say why the MCP servers may not reach everyone yet; the publishers see the note.");
        }

        if (note is { Length: > MaxReviewNote })
        {
            throw new ProblemException(422, $"A review note is at most {MaxReviewNote:N0} characters; this one has {note.Length:N0}.");
        }

        await using var transaction = await db.Database.BeginTransactionAsync(cancellationToken);
        await db.LockNamespaceAsync(ns, cancellationToken);
        var (package, version) = await FindVersionAsync(ns, packageId, versionText, cancellationToken);
        if (version.McpApproval == McpApproval.NotRequired)
        {
            throw ProblemException.NotFound($"An MCP server in {ns}/{packageId} {versionText}");
        }

        var now = timeProvider.GetUtcNow().UtcDateTime;
        version.McpApproval = approve ? McpApproval.Approved : McpApproval.Rejected;
        version.McpReviewedBy = identity.Account;
        version.McpReviewedAt = now;
        version.McpReviewNote = note;
        db.Audit(identity.Account, approve ? "review.approve" : "review.reject", package.CanonicalId, note is null ? version.Version : $"{version.Version}: {note}", now);
        notifications.Notify(
            await notifications.OwnersAsync(ns, cancellationToken),
            identity.UserId,
            "review.decided",
            approve ? $"An admin approved the MCP servers in {package.Name} {version.Version}. Everyone who can see the package gets it now." : $"An admin kept {package.Name} {version.Version} from the public: {note}",
            $"/p/{ns}/{packageId}");
        await db.SaveChangesAsync(cancellationToken);
        await transaction.CommitAsync(cancellationToken);
        logger.LogInformation("{Account} {Decision} the MCP servers in {Package} {Version}.", identity.Account, approve ? "approved" : "rejected", package.CanonicalId, version.Version);
    }

    /// <summary>
    /// Pulls a package from every PC, or puts it back. A revoked package leaves the catalog, and clients uninstall it;
    /// restoring does not reinstall it anywhere. Team owners (or the namespace's owner) and admins only.
    /// </summary>
    public async Task SetRevokedAsync(MarketplaceIdentity identity, string ns, string packageId, bool revoked, CancellationToken cancellationToken)
    {
        await CheckManagerAsync(identity, ns, cancellationToken);
        await using var transaction = await db.Database.BeginTransactionAsync(cancellationToken);
        await db.LockNamespaceAsync(ns, cancellationToken);
        var package = await db.Packages.SingleOrDefaultAsync(candidate => candidate.Namespace == ns && candidate.PackageId == packageId, cancellationToken)
            ?? throw ProblemException.NotFound($"The package {ns}/{packageId}");
        if (!revoked && package.RevokedByAdmin && !identity.IsAdmin)
        {
            throw new ProblemException(403, "An admin removed this package from every PC, so only an admin can restore it.");
        }

        // An admin revoking what its owners already revoked takes the revoke over, so they can't restore it.
        var adminTakesOver = revoked && identity.IsAdmin && package.RevokedAt is not null && !package.RevokedByAdmin;
        if (package.RevokedAt is not null != revoked || adminTakesOver)
        {
            var now = timeProvider.GetUtcNow().UtcDateTime;
            package.RevokedAt = revoked ? now : null;
            package.RevokedBy = revoked ? identity.Account : null;
            package.RevokedByAdmin = revoked && identity.IsAdmin;
            package.UpdatedAt = now;
            db.Audit(identity.Account, revoked ? "revoke" : "restore", package.CanonicalId, null, now);
            if (revoked && identity.IsAdmin)
            {
                notifications.Notify(await notifications.OwnersAsync(ns, cancellationToken), identity.UserId, "package.revoked", $"An admin removed {package.Name} from every PC.", $"/p/{ns}/{packageId}");
            }

            await db.SaveChangesAsync(cancellationToken);
            logger.LogInformation("{Account} {Action} {Package}.", identity.Account, revoked ? "revoked" : "restored", package.CanonicalId);
        }

        await transaction.CommitAsync(cancellationToken);
    }

    /// <summary>
    /// Withdraws or restores a version. A withdrawn version leaves the catalog; existing installations keep it. The
    /// listing follows whichever version is newest afterwards.
    /// </summary>
    public async Task SetYankedAsync(MarketplaceIdentity identity, string ns, string packageId, string versionText, bool yanked, CancellationToken cancellationToken)
    {
        CheckOwner(identity, ns);
        await using var transaction = await db.Database.BeginTransactionAsync(cancellationToken);
        await db.LockNamespaceAsync(ns, cancellationToken);
        var (package, version) = await FindVersionAsync(ns, packageId, versionText, cancellationToken);
        if (!yanked && version.PurgedAt is not null)
        {
            throw new ProblemException(409, $"{ns}/{packageId} {version.Version} was purged, so it can't come back. Publish a new version.");
        }

        if (version.Yanked != yanked)
        {
            var now = timeProvider.GetUtcNow().UtcDateTime;
            version.Yanked = yanked;
            if (LatestVersion(package) is { } live)
            {
                ApplyListing(package, live, now);
            }

            package.UpdatedAt = now;
            db.Audit(identity.Account, yanked ? "yank" : "unyank", package.CanonicalId, version.Version, now);
            await db.SaveChangesAsync(cancellationToken);
            logger.LogInformation("{Account} {Action} {Package} {Version}.", identity.Account, yanked ? "withdrew" : "restored", package.CanonicalId, version.Version);
        }

        await transaction.CommitAsync(cancellationToken);
    }

    /// <summary>Withdraws every version of a package a repository no longer holds (<c>publish-repo --prune</c>); installs stay.</summary>
    public async Task ArchiveAsync(MarketplaceIdentity identity, string ns, string packageId, CancellationToken cancellationToken)
    {
        await using var transaction = await db.Database.BeginTransactionAsync(cancellationToken);
        await db.LockNamespaceAsync(ns, cancellationToken);
        var package = await db.Packages.Include(candidate => candidate.Versions)
            .SingleAsync(candidate => candidate.Namespace == ns && candidate.PackageId == packageId, cancellationToken);
        var now = timeProvider.GetUtcNow().UtcDateTime;
        foreach (var version in package.Versions)
        {
            version.Yanked = true;
        }

        package.UpdatedAt = now;
        db.Audit(identity.Account, "archive", package.CanonicalId, "removed from its repository", now);
        await db.SaveChangesAsync(cancellationToken);
        await transaction.CommitAsync(cancellationToken);
    }

    /// <summary>Marks a package deprecated, with an optional replacement, or (with null) undoes it. Publishers only.</summary>
    public async Task SetDeprecationAsync(MarketplaceIdentity identity, string ns, string packageId, Deprecation? deprecation, CancellationToken cancellationToken)
    {
        CheckOwner(identity, ns);
        if (deprecation?.ReplacedBy is { } replacement && !Regex.IsMatch(replacement, "^[a-z][a-z0-9-]{1,15}/[a-z0-9][a-z0-9-]{0,63}$"))
        {
            throw new ProblemException(422, $"The replacement is a package id like data-team/warehouse, not {replacement}.");
        }

        if (deprecation?.Message is { Length: > 1024 })
        {
            throw new ProblemException(422, "A deprecation message is at most 1,024 characters.");
        }

        var package = await db.Packages.SingleOrDefaultAsync(candidate => candidate.Namespace == ns && candidate.PackageId == packageId, cancellationToken)
            ?? throw ProblemException.NotFound($"The package {ns}/{packageId}");
        var now = timeProvider.GetUtcNow().UtcDateTime;
        package.DeprecatedAt = deprecation is null ? null : package.DeprecatedAt ?? now;
        package.DeprecatedReplacedBy = deprecation?.ReplacedBy;
        package.DeprecationMessage = deprecation?.Message is { Length: > 0 } message ? message.Trim() : null;
        package.UpdatedAt = now;
        db.Audit(identity.Account, deprecation is null ? "undeprecate" : "deprecate", package.CanonicalId, deprecation?.ReplacedBy, now);
        await db.SaveChangesAsync(cancellationToken);
    }

    /// <summary>A team owner takes a package off Git: the portal may edit it again, and <c>publish-repo</c> stops pruning it.</summary>
    public async Task DetachGitAsync(MarketplaceIdentity identity, string ns, string packageId, CancellationToken cancellationToken)
    {
        await CheckManagerAsync(identity, ns, cancellationToken);
        var package = await db.Packages.SingleOrDefaultAsync(candidate => candidate.Namespace == ns && candidate.PackageId == packageId, cancellationToken)
            ?? throw ProblemException.NotFound($"The package {ns}/{packageId}");
        if (package.ManagedByGit)
        {
            var now = timeProvider.GetUtcNow().UtcDateTime;
            package.ManagedByGit = false;
            package.UpdatedAt = now;
            db.Audit(identity.Account, "git.detach", package.CanonicalId, null, now);
            await db.SaveChangesAsync(cancellationToken);
        }
    }

    /// <summary>
    /// Deletes a package and frees its id. Its managers may while nobody ever installed it; admins always.
    /// Stored archives go last and best effort: a leftover is harmless, and a retry with the same bytes adopts it.
    /// </summary>
    public async Task DeleteAsync(MarketplaceIdentity identity, string ns, string packageId, CancellationToken cancellationToken)
    {
        await CheckManagerAsync(identity, ns, cancellationToken);
        var target = $"{ns}/{packageId}";
        await using var transaction = await db.Database.BeginTransactionAsync(cancellationToken);
        await db.LockNamespaceAsync(ns, cancellationToken);
        var package = await db.Packages.Include(candidate => candidate.Versions)
            .SingleOrDefaultAsync(candidate => candidate.Namespace == ns && candidate.PackageId == packageId, cancellationToken)
            ?? throw ProblemException.NotFound($"The package {ns}/{packageId}");
        if (package.RevokedByAdmin && !identity.IsAdmin)
        {
            // Deleting would free the id for a fresh, unreviewed republish.
            throw new ProblemException(403, $"An admin removed {package.Name} from every PC. Ask the marketplace admins to delete it.");
        }

        if (!identity.IsAdmin && await events.EverInstalledAsync(target, cancellationToken))
        {
            throw new ProblemException(409, $"People have installed {package.Name}, so it can't be deleted. Use Remove from every PC instead.");
        }

        // Deleting takes its reports along, and a problem report is the admins' to close.
        if (!identity.IsAdmin && await db.Reports.AnyAsync(report => report.PackageId == package.Id && report.ResolvedAt == null, cancellationToken))
        {
            throw new ProblemException(409, $"Someone reported a problem with {package.Name} that the marketplace admins haven't closed yet, so it can't be deleted. Ask the admins to look at the report.");
        }

        var now = timeProvider.GetUtcNow().UtcDateTime;
        var paths = package.Versions.Where(version => version.PurgedAt is null).Select(version => version.StoragePath).ToArray();
        // Versions, reports, and feedback go with the row; the share rule and bundle entries name it by id.
        db.Packages.Remove(package);
        await db.AccessRules.Where(rule => rule.Target == target).ExecuteDeleteAsync(cancellationToken);
        foreach (var bundle in await db.Bundles.Where(bundle => bundle.Members.Contains(target)).ToListAsync(cancellationToken))
        {
            bundle.Members = bundle.Members.Where(member => member != target).ToArray();
            if (bundle.Members.Length == 0)
            {
                // A bundle holds at least one package, so its last one takes it along.
                var bundleId = bundle.CanonicalId;
                db.Bundles.Remove(bundle);
                await db.AccessRules.Where(rule => rule.Target == bundleId).ExecuteDeleteAsync(cancellationToken);
                db.Audit(identity.Account, "bundle.delete", bundleId, $"its last package, {target}, was deleted", now);
            }
        }

        db.Audit(identity.Account, "delete", target, $"{package.Versions.Count} versions", now);
        await db.SaveChangesAsync(cancellationToken);
        await transaction.CommitAsync(cancellationToken);
        // Committed: a client that hangs up now must not leave the archives behind.
        foreach (var path in paths)
        {
            try
            {
                await store.DeleteAsync(path, CancellationToken.None);
            }
            catch (ProblemException problem)
            {
                logger.LogWarning("Deleted {Package} but left {Path} in the package store: {Problem}", target, path, problem.Title);
            }
        }
    }

    /// <summary>
    /// An admin deletes a version's stored archive for good, for a leaked secret say: the version is withdrawn and
    /// marked purged in the database first, so a failed store delete can simply be retried.
    /// </summary>
    public async Task PurgeAsync(MarketplaceIdentity identity, string ns, string packageId, string versionText, CancellationToken cancellationToken)
    {
        await using var transaction = await db.Database.BeginTransactionAsync(cancellationToken);
        await db.LockNamespaceAsync(ns, cancellationToken);
        var (package, version) = await FindVersionAsync(ns, packageId, versionText, cancellationToken);
        if (version.PurgedAt is null)
        {
            var now = timeProvider.GetUtcNow().UtcDateTime;
            version.Yanked = true;
            version.PurgedAt = now;
            version.PurgedBy = identity.Account;
            if (LatestVersion(package) is { } live)
            {
                ApplyListing(package, live, now);
            }

            db.Audit(identity.Account, "purge", package.CanonicalId, version.Version, now);
            await db.SaveChangesAsync(cancellationToken);
        }

        await transaction.CommitAsync(cancellationToken);
        // Committed: a client that hangs up now must not leave the archive behind.
        await store.DeleteAsync(version.StoragePath, CancellationToken.None);
        logger.LogWarning("{Account} purged {Package} {Version}.", identity.Account, package.CanonicalId, version.Version);
    }

    /// <summary>The newest version: the highest one not withdrawn, unless the package was revoked.</summary>
    public static PackageVersion? LatestVersion(Package package) =>
        package.RevokedAt is not null
            ? null
            : package.Versions.Where(version => !version.Yanked).MaxBy(version => SemVer.Parse(version.Version));

    /// <summary>The newest version an audience that needs review may get: no MCP servers, or approved ones.</summary>
    public static PackageVersion? ReviewedVersion(Package package) =>
        package.RevokedAt is not null
            ? null
            : package.Versions.Where(version => !version.Yanked && version.McpApproval is McpApproval.NotRequired or McpApproval.Approved).MaxBy(version => SemVer.Parse(version.Version));

    /// <summary>The patch after the highest version ever used, the suggested next version.</summary>
    public static SemVer NextPatch(Package? package) =>
        package?.Versions.Select(version => SemVer.Parse(version.Version)).Max() is { } highest
            ? highest with { Patch = highest.Patch + 1 }
            : new SemVer(1, 0, 0);

    public static SemVer ParseVersion(string text) =>
        SemVer.TryParse(text, out var semver)
            ? semver
            : throw new ProblemException(422, text.Contains('-')
                ? $"{text} is a pre-release. The marketplace takes release versions only (major.minor.patch, for example 1.2.0)."
                : $"{text} is not a version number. Use major.minor.patch, for example 1.2.0.");

    /// <summary>Lowercases and deduplicates tags someone typed; an invalid tag or too many is a 422, never silently dropped.</summary>
    public static string[] NormalizeTags(IEnumerable<string> tags)
    {
        var normalized = tags.Select(tag => tag.Trim().ToLowerInvariant()).Where(tag => tag.Length > 0).Distinct(StringComparer.Ordinal).ToArray();
        if (normalized.FirstOrDefault(tag => !ValidTag(tag)) is { } invalid)
        {
            throw new ProblemException(422, $"The tag \"{invalid}\" is not valid. A tag is up to {MaxTagLength} lowercase letters, digits, and single hyphens.");
        }

        if (normalized.Length > MaxTags)
        {
            throw new ProblemException(422, $"A version has at most {MaxTags} tags; this one has {normalized.Length}.");
        }

        return normalized;
    }

    /// <summary>Typed tags first, then those found in the manifest and SKILL.md headers that are valid, up to the limit.</summary>
    public static string[] MergeTags(string[] given, IEnumerable<string> found) =>
        given.Concat(found.Select(tag => tag.Trim().ToLowerInvariant().Replace(' ', '-')).Where(ValidTag))
            .Distinct(StringComparer.Ordinal)
            .Take(MaxTags)
            .ToArray();

    private static bool ValidTag(string tag) => tag.Length <= MaxTagLength && TagPattern().IsMatch(tag);

    private static string[] ComponentKinds(InspectedPackage package) =>
        [.. package.Skills.Length > 0 ? ["skill"] : Array.Empty<string>(), .. package.McpServers.Length > 0 ? [McpServerKind] : Array.Empty<string>()];

    private static void DeleteDirectory(string directory)
    {
        try
        {
            Directory.Delete(directory, recursive: true);
        }
        catch (DirectoryNotFoundException)
        {
        }
        catch (IOException)
        {
        }
        catch (UnauthorizedAccessException)
        {
        }
    }

    public static void CheckTarget(MarketplaceIdentity identity, string ns, string packageId)
    {
        CheckOwner(identity, ns);
        CheckIds(ns, packageId);
    }

    /// <summary>Publishing and content changes: the namespace's owner, a team publisher or owner, a token or pipeline of the team, or an admin.</summary>
    public static void CheckOwner(MarketplaceIdentity identity, string ns)
    {
        if (!identity.Owns(ns))
        {
            throw identity.IsMachine
                ? new ProblemException(403, $"{identity.Account} may not publish to {ns}. A team owner creates a publish token for {ns}, or registers this pipeline under the team's CI settings.")
                : identity.InTeam(ns)
                    ? new ProblemException(403, $"{identity.Account} is a member of {ns}, not a publisher. Ask a team owner to make you a publisher.")
                    : ProblemException.NotOwner(identity.Account, ns);
        }
    }

    /// <summary>Destructive changes (revoke, delete, detach): a team's owners, a personal namespace's owner, or an admin.</summary>
    public async Task CheckManagerAsync(MarketplaceIdentity identity, string ns, CancellationToken cancellationToken)
    {
        CheckOwner(identity, ns);
        var kind = await db.Publishers.Where(publisher => publisher.Namespace == ns).Select(publisher => (PublisherKind?)publisher.Kind).SingleOrDefaultAsync(cancellationToken);
        if (kind == PublisherKind.Team && !identity.IsTeamOwner(ns))
        {
            throw new ProblemException(403, $"Only the owners of {ns} can do that.");
        }
    }

    private static void CheckIds(string ns, string packageId)
    {
        if (!IdentityResolver.SourceIdPattern().IsMatch(ns))
        {
            throw new ProblemException(422, $"{ns} is not a valid namespace.");
        }

        if (!PackageIdPattern().IsMatch(packageId))
        {
            throw new ProblemException(422, $"{packageId} is not a valid package id.");
        }
    }

    private async Task<(Package Package, PackageVersion Version)> FindVersionAsync(string ns, string packageId, string versionText, CancellationToken cancellationToken)
    {
        var package = await db.Packages
            .Include(candidate => candidate.Versions)
            .SingleOrDefaultAsync(candidate => candidate.Namespace == ns && candidate.PackageId == packageId, cancellationToken);
        var version = package?.Versions.SingleOrDefault(candidate => candidate.Version == versionText);
        return package is not null && version is not null ? (package, version) : throw ProblemException.NotFound($"{ns}/{packageId} {versionText}");
    }

    /// <summary>
    /// The namespace's publisher row. A person's and a team's exist from sign-in and creation; <c>official</c> is created
    /// on its first publish. Call it inside a transaction holding the namespace lock.
    /// </summary>
    public async Task<Publisher> ClaimPublisherAsync(MarketplaceIdentity identity, string ns, DateTime now, CancellationToken cancellationToken)
    {
        var publisher = await db.Publishers.FindAsync([ns], cancellationToken);
        if (publisher is null)
        {
            if (ns != MarketplaceIdentity.OfficialNamespace)
            {
                throw ProblemException.NotFound($"The namespace {ns}");
            }

            publisher = db.Publishers.Add(new Publisher { Namespace = ns, DisplayName = "Official", Kind = PublisherKind.Official, FirstSeenAt = now }).Entity;
        }

        return publisher;
    }

    /// <summary>
    /// Stores a version's archive. The store is immutable and outside the database transaction, so a
    /// publish that failed after its upload leaves the blob behind; a retry with the same bytes adopts it.
    /// </summary>
    /// <returns>The path the archive is stored at, relative like <paramref name="storagePath"/>.</returns>
    private async Task<(string Path, StoredArtifact Stored)> StoreAsync(string storagePath, ReadOnlyMemory<byte> archive, string label, CancellationToken cancellationToken)
    {
        var digest = Convert.ToHexStringLower(SHA256.HashData(archive.Span));
        try
        {
            return (storagePath, await store.PutAsync(storagePath, archive, cancellationToken));
        }
        catch (ArtifactConflictException)
        {
            byte[] existing;
            try
            {
                existing = await store.GetAsync(storagePath, cancellationToken);
            }
            catch (InvalidOperationException) when (!storagePath.EndsWith(".alt.zip", StringComparison.Ordinal))
            {
                // Artifact Keeper keeps a deleted artifact's path reserved: the version of a package deleted
                // under this id. Store this one next to it, named by its content so a retry finds it again.
                return await StoreAsync($"{storagePath[..^".zip".Length]}.{digest[..12]}.alt.zip", archive, label, cancellationToken);
            }

            if (!existing.AsSpan().SequenceEqual(archive.Span))
            {
                throw new ProblemException(409, $"{label} is already in the package store with different content, left by an earlier publish that did not finish. Publish a new version number.");
            }

            logger.LogWarning("Adopted the stored archive at {Path} left by an unfinished publish.", storagePath);
            return (storagePath, new StoredArtifact(storagePath, digest, archive.Length));
        }
    }

    /// <summary>Copies a version's name, description, and tags onto the package listing.</summary>
    private static void ApplyListing(Package package, PackageVersion version, DateTime now)
    {
        var manifest = JsonNode.Parse(version.ManifestJson) as JsonObject;
        package.Name = manifest?["name"]?.GetValue<string>() ?? package.PackageId;
        package.Description = manifest?["description"]?.GetValue<string>()
            ?? (version.ComponentKinds.Length == 0 ? null : $"{string.Join(", ", version.ComponentKinds)} package.")
            ?? package.Name;
        package.Tags = version.Tags.Length > 0 ? version.Tags : package.Tags;
        package.UpdatedAt = now;
    }

    private static string? Clip(string? text, int max) => text is null ? null : text.Length <= max ? text : text[..max];

    [GeneratedRegex("^[a-z0-9](?:[a-z0-9]|-(?=[a-z0-9])){0,63}$")]
    public static partial Regex PackageIdPattern();

    [GeneratedRegex("^[a-z0-9](?:[a-z0-9]|-(?=[a-z0-9]))*$")]
    private static partial Regex TagPattern();
}
