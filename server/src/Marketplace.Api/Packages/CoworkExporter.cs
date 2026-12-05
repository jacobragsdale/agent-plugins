using System.IO.Compression;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using Marketplace.Api.Access;
using Marketplace.Api.Auth;
using Marketplace.Api.Catalog;
using Marketplace.Api.Data;
using Marketplace.Api.Storage;

namespace Marketplace.Api.Packages;

/// <summary>A Cowork plugin zip and the name to download it as.</summary>
public sealed record CoworkExport(byte[] Bytes, string FileName);

/// <summary>
/// Turns a package, or a bundle's packages, into a Claude Cowork plugin: <c>.claude-plugin/plugin.json</c>, each skill
/// under <c>skills/&lt;ns&gt;-&lt;skill&gt;/</c> with its frontmatter name to match, and the MCP servers in <c>.mcp.json</c>
/// keyed <c>&lt;ns&gt;-&lt;server&gt;</c>. <c>${VAR}</c> placeholders are kept as written; no secret is ever filled in.
/// </summary>
public sealed partial class CoworkExporter(MarketplaceDbContext db, AccessService access, BundleService bundles, IArtifactStore store)
{
    private static readonly JsonSerializerOptions Indented = new() { WriteIndented = true };

    public async Task<CoworkExport> PackageAsync(MarketplaceIdentity identity, string ns, string packageId, CancellationToken cancellationToken)
    {
        var (package, live) = await access.VisiblePackageAsync(identity, ns, packageId, cancellationToken);
        if (live is null)
        {
            throw ProblemException.NotFound($"A live version of {ns}/{packageId}");
        }

        var author = await AuthorAsync(ns, cancellationToken);
        var plugin = new Plugin($"{ns}-{packageId}", live.Version, package.Description, author);
        await AddAsync(plugin, package, live, cancellationToken);
        return new CoworkExport(plugin.Zip(), $"{ns}-{packageId}-cowork.zip");
    }

    /// <summary>A bundle's members the caller may install, as one plugin versioned by the bundle's last change.</summary>
    public async Task<CoworkExport> BundleAsync(MarketplaceIdentity identity, string ns, string bundleId, CancellationToken cancellationToken)
    {
        var bundle = await bundles.VisibleBundleAsync(identity, ns, bundleId, cancellationToken);
        var viewer = await access.ViewerAsync(identity, cancellationToken);
        var packages = (await access.AllPackagesAsync(cancellationToken)).ToDictionary(package => package.CanonicalId, StringComparer.Ordinal);
        var author = await AuthorAsync(ns, cancellationToken);
        var updated = bundle.UpdatedAt;
        var plugin = new Plugin($"{ns}-{bundleId}", $"{updated.Year}.{updated.Month}.{updated.Day}", bundle.Description.Length > 0 ? bundle.Description : bundle.Name, author);
        foreach (var member in bundle.Members)
        {
            if (packages.GetValueOrDefault(member) is { } package && viewer.Live(package) is { } live)
            {
                await AddAsync(plugin, package, live, cancellationToken);
            }
        }

        if (plugin.Empty)
        {
            throw ProblemException.NotFound($"A package you can install in {ns}/{bundleId}");
        }

        return new CoworkExport(plugin.Zip(), $"{ns}-{bundleId}-cowork.zip");
    }

    private async Task<string> AuthorAsync(string ns, CancellationToken cancellationToken) =>
        CatalogService.PublisherOf(ns, (await CatalogService.PublishersAsync(db, [ns], cancellationToken)).GetValueOrDefault(ns)).DisplayName;

    private async Task AddAsync(Plugin plugin, Package package, PackageVersion live, CancellationToken cancellationToken)
    {
        var files = ArchiveInspector.ReadFiles(await store.GetAsync(live.StoragePath, cancellationToken));
        var ns = package.Namespace;
        foreach (var skill in SkillFacts.FromJson(live.SkillsJson))
        {
            if (skill.Path?.TrimEnd('/') is not { Length: > 0 } path)
            {
                continue;
            }

            var folder = $"skills/{Prefixed(ns, skill.Name)}";
            foreach (var (name, bytes) in files.Where(file => file.Key.StartsWith(path + "/", StringComparison.Ordinal)))
            {
                var relative = name[(path.Length + 1)..];
                plugin.Files[$"{folder}/{relative}"] = relative == "SKILL.md" ? Rename(bytes, Prefixed(ns, skill.Name)) : bytes;
            }
        }

        foreach (var server in McpServerFacts.FromJson(live.McpServersJson))
        {
            var document = server.Path is { } documentPath && files.TryGetValue(documentPath, out var bytes) ? JsonNode.Parse(bytes) : null;
            var original = document?["mcpServers"]?[server.Name] as JsonObject;
            var entry = new JsonObject();
            if (server.Remote)
            {
                entry["type"] = server.Transport == "sse" ? "sse" : "http";
                entry["url"] = server.Url;
                if (original?["headers"] is JsonObject headers && headers.Count > 0)
                {
                    entry["headers"] = headers.DeepClone();
                }
            }
            else
            {
                entry["command"] = server.Command;
                entry["args"] = new JsonArray(server.Args.Select(arg => (JsonNode?)JsonValue.Create(arg)).ToArray());
                if (original?["env"] is JsonObject env && env.Count > 0)
                {
                    entry["env"] = env.DeepClone();
                }
            }

            plugin.Servers[Prefixed(ns, server.Name)] = entry;
        }
    }

    /// <summary>Names a skill or server after its namespace, as the desktop app installs it, unless it already is.</summary>
    private static string Prefixed(string ns, string name) =>
        name.StartsWith(ns + "-", StringComparison.Ordinal) ? name : $"{ns}-{name}";

    /// <summary>Sets the SKILL.md frontmatter <c>name:</c> to the exported folder name, which Cowork requires to match.</summary>
    private static byte[] Rename(byte[] skill, string name)
    {
        var text = Encoding.UTF8.GetString(skill);
        var renamed = FrontmatterName().Replace(text, $"${{prefix}}name: {name}", 1);
        return Encoding.UTF8.GetBytes(renamed);
    }

    [GeneratedRegex(@"(?<prefix>\A(?:﻿)?---\r?\n(?:(?!---)[^\n]*\n)*?)name:[^\r\n]*")]
    private static partial Regex FrontmatterName();

    private sealed class Plugin(string name, string version, string description, string author)
    {
        public SortedDictionary<string, byte[]> Files { get; } = new(StringComparer.Ordinal);

        public SortedDictionary<string, JsonNode> Servers { get; } = new(StringComparer.Ordinal);

        public bool Empty => Files.Count == 0 && Servers.Count == 0;

        public byte[] Zip()
        {
            using var buffer = new MemoryStream();
            using (var zip = new ZipArchive(buffer, ZipArchiveMode.Create, leaveOpen: true))
            {
                var manifest = new JsonObject
                {
                    ["name"] = name,
                    ["version"] = version,
                    ["description"] = description,
                    ["author"] = new JsonObject { ["name"] = author },
                };
                Write(zip, ".claude-plugin/plugin.json", Encoding.UTF8.GetBytes(manifest.ToJsonString(Indented) + "\n"));
                foreach (var (path, bytes) in Files)
                {
                    Write(zip, path, bytes);
                }

                if (Servers.Count > 0)
                {
                    var servers = new JsonObject();
                    foreach (var (key, server) in Servers)
                    {
                        servers[key] = server.DeepClone();
                    }

                    Write(zip, ".mcp.json", Encoding.UTF8.GetBytes(new JsonObject { ["mcpServers"] = servers }.ToJsonString(Indented) + "\n"));
                }
            }

            return buffer.ToArray();
        }

        private static void Write(ZipArchive zip, string path, byte[] bytes)
        {
            var entry = zip.CreateEntry(path, CompressionLevel.Optimal);
            entry.LastWriteTime = new DateTimeOffset(2000, 1, 1, 0, 0, 0, TimeSpan.Zero);
            using var stream = entry.Open();
            stream.Write(bytes);
        }
    }
}
