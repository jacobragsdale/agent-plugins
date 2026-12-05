using System.Text;
using Marketplace.Api.Auth;
using Marketplace.Api.Configuration;
using Marketplace.Api.Data;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.Options;

namespace Marketplace.Api.Packages;

/// <summary>
/// What <c>publish-repo</c> was asked to do. <see cref="SourceRepoUrl"/>, <see cref="SourceBranch"/>, and
/// <see cref="SourceCommit"/> are stored with each version it publishes; with a repository URL, packages it
/// published before that the repository no longer holds are reported, or with <see cref="Prune"/> archived.
/// </summary>
public sealed record RepositoryRequest(
    string Namespace,
    byte[] Archive,
    bool DryRun,
    bool Prune,
    string? SourceRepoUrl,
    string? SourceBranch,
    string? SourceCommit,
    string? Changelog);

/// <summary>
/// One package of a repository publish. <see cref="Action"/> is <c>published</c>, <c>unchanged</c>,
/// <c>would-publish</c>, or <c>failed</c>; <see cref="Version"/> is the version it takes (or has, when unchanged) and
/// <see cref="LiveVersion"/> the one live before. <see cref="PackageId"/> is null for a folder that could not be read.
/// </summary>
public sealed record RepositoryPackage(
    string? PackageId,
    string Path,
    string Action,
    string? Version,
    string? LiveVersion,
    string[] Tags,
    ValidationError[] Errors,
    DryRunFile[] Files,
    string[] Warnings);

/// <summary>A package this repository published before and no longer holds. <see cref="Action"/> is <c>reported</c> or <c>archived</c>.</summary>
public sealed record RemovedPackage(string PackageId, string Action);

public sealed record RepositoryPublish(string Namespace, bool DryRun, RepositoryPackage[] Packages, RemovedPackage[] Removed)
{
    public bool Failed => Packages.Any(package => package.Action == RepositoryPublishService.Failed);
}

/// <summary>
/// Publishes every package in a repository to one namespace, the way CI does on each merge: skills (each folder with
/// a SKILL.md), MCP documents (<c>mcp/*.json</c>, <c>*.mcp.json</c>), or what its <c>agent-plugins.json</c> declares.
/// Each whose files differ from its live version goes out as the next patch, with where it came from. Nothing
/// publishes unless every package passes, so a repository is never half released by a bad skill.
/// </summary>
public sealed class RepositoryPublishService(
    MarketplaceDbContext db,
    PublishService publish,
    IPackageValidator validator,
    IOptions<ServerOptions> server)
{
    public const string Failed = "failed";
    public const string Published = "published";
    public const string Unchanged = "unchanged";
    public const string WouldPublish = "would-publish";

    public async Task<RepositoryPublish> PublishAsync(MarketplaceIdentity identity, RepositoryRequest request, CancellationToken cancellationToken)
    {
        var ns = request.Namespace;
        PublishService.CheckOwner(identity, ns);
        if (request.Changelog is { Length: > PublishService.MaxChangelog } changelog)
        {
            throw new ProblemException(422, $"The changelog is at most {PublishService.MaxChangelog:N0} characters; this one has {changelog.Length:N0}.");
        }

        if (request.SourceRepoUrl is { Length: > 512 } || request.SourceBranch is { Length: > 256 } || request.SourceCommit is { Length: > 64 })
        {
            throw new ProblemException(422, "sourceRepoUrl is at most 512 characters, sourceBranch 256, and sourceCommit 64.");
        }

        var directory = Path.Combine(Path.GetTempPath(), "marketplace-repository-" + Guid.NewGuid().ToString("N"));
        try
        {
            var input = Path.Combine(directory, "repository");
            var (prefix, hasManifest) = ArchiveInspector.Survey(request.Archive);
            ArchiveInspector.ExtractTo(request.Archive, prefix, input);
            var discovery = await validator.DiscoverAsync(input, ns, cancellationToken);
            var found = discovery.Packages.Select(package => (package.Path, package.PackageId, Stage: Path.Combine(input, package.Path))).ToList();
            var results = discovery.Errors.Select(error => Fail(null, error.Path, [new ValidationError("", error.Message)])).ToList();
            if (!hasManifest)
            {
                foreach (var (path, packageId) in McpDocuments(input, found.Select(package => package.Path).ToArray()))
                {
                    if (!PublishService.PackageIdPattern().IsMatch(packageId))
                    {
                        results.Add(Fail(null, path, [new ValidationError(path, $"{packageId} can't be a package id. Name the file with lowercase letters, digits, and hyphens, like warehouse.mcp.json.")]));
                    }
                    else if (found.Where(other => other.PackageId == packageId).Select(other => other.Path).FirstOrDefault() is { } other)
                    {
                        results.Add(Fail(packageId, path, [new ValidationError(path, $"Two packages are named {packageId}: {Display(other)} and {path}. Rename one.")]));
                    }
                    else
                    {
                        found.Add((path, packageId, Path.Combine(input, path)));
                    }
                }
            }

            if (found.Count == 0 && results.Count == 0)
            {
                throw new ProblemException(422, discovery.Fatal is { } fatal
                    ? fatal.Replace("No skills found: nothing here has a SKILL.md file", "Nothing to publish: nothing here has a SKILL.md file or an MCP document (mcp/*.json, *.mcp.json)", StringComparison.Ordinal)
                    : "Nothing to publish: the repository has no skills or MCP documents.");
            }

            var provenance = new Provenance(Clean(request.SourceRepoUrl), Clean(request.SourceBranch), null, Clean(request.SourceCommit));

            // Plan every package first: its staged archive, its inspection, and the version it would take.
            var planned = new List<(int Index, PublishRequest Request, CheckedArchive Checked)>();
            foreach (var (package, index) in found.Select((package, index) => (package, index)))
            {
                try
                {
                    var staged = Path.Combine(directory, $"{index}.zip");
                    await validator.StageAsync(new StagingRequest(package.Stage, staged, ns, package.PackageId, null, null), cancellationToken);
                    var bytes = await File.ReadAllBytesAsync(staged, cancellationToken);
                    var checkedArchive = await publish.CheckArchiveAsync(ns, package.PackageId, bytes, cancellationToken);
                    var tags = PublishService.MergeTags([], checkedArchive.Package.Tags);
                    if (await publish.UnchangedVersionAsync(ns, package.PackageId, bytes, cancellationToken) is { } live)
                    {
                        results.Add(new RepositoryPackage(package.PackageId, package.Path, Unchanged, live, live, tags, [], [], []));
                        continue;
                    }

                    var publishRequest = new PublishRequest(ns, package.PackageId, await publish.NextVersionAsync(ns, package.PackageId, cancellationToken), [], request.Changelog, bytes, Provenance: provenance with { SourcePath = package.Path });
                    var dry = await publish.DryRunAsync(identity, publishRequest, cancellationToken, checkedArchive);
                    planned.Add((results.Count, publishRequest, checkedArchive));
                    results.Add(new RepositoryPackage(package.PackageId, package.Path, WouldPublish, dry.Version, await LiveVersionAsync(ns, package.PackageId, cancellationToken), dry.Tags, [], dry.Files, dry.Warnings));
                }
                catch (ProblemException problem)
                {
                    results.Add(Fail(package.PackageId, package.Path, Errors(problem)));
                }
            }

            var failed = results.Any(result => result.Action == Failed);
            if (!request.DryRun && !failed)
            {
                foreach (var (index, publishRequest, checkedArchive) in planned)
                {
                    try
                    {
                        var (published, _) = await publish.PublishAsync(identity, publishRequest, cancellationToken, checkedArchive);
                        results[index] = results[index] with { Action = Published, Version = published.Version, Tags = published.Tags, Warnings = published.Warnings };
                    }
                    catch (ProblemException problem)
                    {
                        // Another publish got in between, or the store failed: the rest still go, and a rerun finishes this one.
                        results[index] = results[index] with { Action = Failed, Errors = Errors(problem) };
                    }
                }
            }

            var removed = await RemovedAsync(identity, request, results.Select(result => result.PackageId).OfType<string>().ToHashSet(StringComparer.Ordinal), prune: request.Prune && !request.DryRun && !failed, cancellationToken);
            return new RepositoryPublish(ns, request.DryRun, [.. results.OrderBy(result => result.PackageId ?? result.Path, StringComparer.Ordinal)], removed);
        }
        finally
        {
            try
            {
                Directory.Delete(directory, recursive: true);
            }
            catch (IOException)
            {
            }
            catch (UnauthorizedAccessException)
            {
            }
        }
    }

    /// <summary>
    /// Git-managed packages this repository published (the same URL on their newest version) that it no longer
    /// holds: reported, or with prune archived (every version withdrawn; installs stay).
    /// </summary>
    private async Task<RemovedPackage[]> RemovedAsync(MarketplaceIdentity identity, RepositoryRequest request, HashSet<string> present, bool prune, CancellationToken cancellationToken)
    {
        if (Clean(request.SourceRepoUrl) is not { } url)
        {
            return [];
        }

        var managed = await db.Packages.AsNoTracking()
            .Include(package => package.Versions.Where(version => !version.Yanked))
            .Where(package => package.Namespace == request.Namespace && package.ManagedByGit && package.RevokedAt == null)
            .ToListAsync(cancellationToken);
        var gone = managed
            .Where(package => !present.Contains(package.PackageId) && PublishService.LatestVersion(package)?.SourceRepoUrl == url)
            .Select(package => package.PackageId)
            .Order(StringComparer.Ordinal)
            .ToArray();
        var removed = new List<RemovedPackage>(gone.Length);
        foreach (var packageId in gone)
        {
            if (prune)
            {
                await publish.ArchiveAsync(identity, request.Namespace, packageId, cancellationToken);
            }

            removed.Add(new RemovedPackage(packageId, prune ? "archived" : "reported"));
        }

        return removed.ToArray();
    }

    /// <summary>
    /// MCP documents a repository holds outside its skills: each <c>*.json</c> directly in an <c>mcp</c> folder and each
    /// <c>*.mcp.json</c>, named by its file name. Hidden folders and <c>node_modules</c> are skipped.
    /// </summary>
    private static IEnumerable<(string Path, string PackageId)> McpDocuments(string root, string[] skillPaths)
    {
        var options = new EnumerationOptions { RecurseSubdirectories = true, AttributesToSkip = FileAttributes.Hidden | FileAttributes.System | FileAttributes.ReparsePoint };
        foreach (var file in Directory.EnumerateFiles(root, "*.json", options).Order(StringComparer.Ordinal))
        {
            var relative = Path.GetRelativePath(root, file).Replace('\\', '/');
            var segments = relative.Split('/');
            if (segments.Any(segment => segment.StartsWith('.') || segment == "node_modules")
                || skillPaths.Any(skill => skill.Length == 0 || relative.StartsWith(skill + "/", StringComparison.Ordinal)))
            {
                continue;
            }

            var name = segments[^1];
            if (name.EndsWith(".mcp.json", StringComparison.OrdinalIgnoreCase))
            {
                yield return (relative, name[..^".mcp.json".Length].ToLowerInvariant());
            }
            else if (segments.Length >= 2 && segments[^2] == "mcp")
            {
                yield return (relative, name[..^".json".Length].ToLowerInvariant());
            }
        }
    }

    /// <summary>The report as Markdown, for a pipeline's job summary and log.</summary>
    public string Markdown(RepositoryPublish report)
    {
        var baseUrl = server.Value.PublicBaseUrl.TrimEnd('/');
        var failed = report.Packages.Count(package => package.Action == Failed);
        var going = report.Packages.Count(package => package.Action is WouldPublish or Published);
        var unchanged = report.Packages.Count(package => package.Action == Unchanged);
        var published = report.Packages.Count(package => package.Action == Published);
        var headline = failed > 0 && published > 0 ? $"published {published}, {failed} failed"
            : failed > 0 && report.DryRun ? $"{failed} of {report.Packages.Length} failed (dry run)"
            : failed > 0 ? $"{failed} of {report.Packages.Length} failed, so nothing was published"
            : going == 0 ? $"nothing to publish, {unchanged} unchanged"
            : report.DryRun ? $"{going} to publish, {unchanged} unchanged (dry run)"
            : $"published {published}, {unchanged} unchanged";
        var text = new StringBuilder($"### {report.Namespace}: {headline}\n\n| Package | Version | Change |\n| --- | --- | --- |\n");
        foreach (var package in report.Packages)
        {
            var name = package.PackageId is { } id ? $"[{id}]({baseUrl}/p/{report.Namespace}/{id})" : $"`{package.Path}`";
            var version = package.Action switch
            {
                WouldPublish or Published when package.LiveVersion is null => $"{package.Version} (new)",
                WouldPublish or Published => $"{package.LiveVersion} → {package.Version}",
                Unchanged => package.Version,
                _ => package.LiveVersion ?? "",
            };
            var change = package.Action switch
            {
                WouldPublish or Published when package.LiveVersion is null => $"{package.Files.Length} file(s)",
                WouldPublish or Published => string.Join(", ", package.Files.Where(file => file.Status != "same").Select(file => $"{file.Status} `{file.Path}`")),
                Unchanged => "unchanged",
                _ => "**failed**, see below",
            };
            text.Append($"| {name} | {version} | {change} |\n");
        }

        foreach (var package in report.Packages.Where(package => package.Errors.Length > 0 || package.Warnings.Length > 0))
        {
            text.Append($"\n**{package.PackageId ?? package.Path}**{(package.Path.Length > 0 && package.PackageId is not null ? $" (`{package.Path}`)" : "")}\n\n");
            foreach (var error in package.Errors)
            {
                text.Append($"- {(error.Path.Length > 0 ? $"`{error.Path}`: " : "")}{error.Message}\n");
            }

            foreach (var warning in package.Warnings)
            {
                text.Append($"- Warning: {warning}\n");
            }
        }

        if (report.Removed.Length > 0)
        {
            var archived = report.Removed.Where(removed => removed.Action == "archived").Select(removed => removed.PackageId).ToArray();
            var reported = report.Removed.Where(removed => removed.Action == "reported").Select(removed => removed.PackageId).ToArray();
            if (archived.Length > 0)
            {
                text.Append($"\nArchived, because the repository no longer holds them: {string.Join(", ", archived)}.\n");
            }

            if (reported.Length > 0)
            {
                text.Append($"\nNo longer in the repository (publish with prune to archive them): {string.Join(", ", reported)}.\n");
            }
        }

        return text.ToString();
    }

    private async Task<string?> LiveVersionAsync(string ns, string packageId, CancellationToken cancellationToken)
    {
        var package = await db.Packages.AsNoTracking()
            .Include(candidate => candidate.Versions)
            .SingleOrDefaultAsync(candidate => candidate.Namespace == ns && candidate.PackageId == packageId, cancellationToken);
        return package is null ? null : PublishService.LatestVersion(package)?.Version;
    }

    private static string Display(string path) => path.Length == 0 ? "the top folder" : path;

    private static string? Clean(string? value) => string.IsNullOrWhiteSpace(value) ? null : value.Trim();

    private static RepositoryPackage Fail(string? packageId, string path, ValidationError[] errors) =>
        new(packageId, path, Failed, null, null, [], errors, [], []);

    private static ValidationError[] Errors(ProblemException problem) =>
        problem.Errors.Count > 0 ? [.. problem.Errors] : [new ValidationError("", problem.Title)];
}
