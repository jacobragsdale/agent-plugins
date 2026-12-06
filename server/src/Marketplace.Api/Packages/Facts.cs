using System.Security.Cryptography;
using System.Text.Json;
using Marketplace.Api.Configuration;

namespace Marketplace.Api.Packages;

/// <summary>One environment variable an MCP server reads, with the setup hints its publisher declared.</summary>
public sealed record EnvVarFacts(string Name, bool Required = true, bool Secret = false, string? Description = null, string? HelpUrl = null);

/// <summary>
/// What one MCP server runs or connects to, as <c>validate-source inspect</c> reports it: names only, never header or
/// environment values. <see cref="Auth"/> is <c>none</c>, <c>negotiate</c>, or <c>entra</c> for remote servers;
/// <see cref="Runtime"/> is <c>uv</c>, <c>node</c>, or <c>docker</c> when the command says so. <see cref="Path"/> is the
/// MCP document in the archive.
/// </summary>
public sealed record McpServerFacts(
    string Name,
    string Transport,
    string? Url,
    string? Command,
    string[] Args,
    string? Auth,
    string? Runtime,
    string[] HeaderNames,
    EnvVarFacts[] Env,
    string? Path = null)
{
    private static readonly JsonSerializerOptions Web = new(JsonSerializerDefaults.Web);

    public bool Remote => Transport is "streamable-http" or "sse";

    public static string ToJson(IReadOnlyList<McpServerFacts> servers) => JsonSerializer.Serialize(servers, Web);

    public static McpServerFacts[] FromJson(string? json) =>
        json is null ? [] : JsonSerializer.Deserialize<McpServerFacts[]>(json, Web) ?? [];

    /// <summary>
    /// What an approval covers: each server's name, transport, command, arguments, and URL. A later version that
    /// launches exactly the same is approved with it.
    /// </summary>
    public static string LaunchSpec(IEnumerable<McpServerFacts> servers)
    {
        var spec = JsonSerializer.Serialize(servers.OrderBy(server => server.Name, StringComparer.Ordinal).Select(server => new { server.Name, server.Transport, server.Command, server.Args, server.Url }), Web);
        return Convert.ToHexStringLower(SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(spec)));
    }
}

/// <summary>A skill in a package version: its name (the component id), description, tags, folder, and whether it includes runnable scripts.</summary>
public sealed record SkillFacts(string Name, string? Description, string[] Tags, string? Path, bool HasScripts = false)
{
    private static readonly JsonSerializerOptions Web = new(JsonSerializerDefaults.Web);

    public static string ToJson(IReadOnlyList<SkillFacts> skills) => JsonSerializer.Serialize(skills, Web);

    public static SkillFacts[] FromJson(string? json) =>
        json is null ? [] : JsonSerializer.Deserialize<SkillFacts[]>(json, Web) ?? [];
}

/// <summary>A package's deprecation: an optional replacement (<c>ns/pkg</c>) and message.</summary>
public sealed record Deprecation(string? ReplacedBy, string? Message);

/// <summary>One package as <c>validate-source inspect</c> describes it. <see cref="Kind"/> is <c>skill</c>, <c>mcp</c>, or <c>mixed</c>.</summary>
public sealed record InspectedPackage(
    string PackageId,
    string? Name,
    string? Description,
    string[] Tags,
    string Kind,
    Deprecation? Deprecated,
    SkillFacts[] Skills,
    McpServerFacts[] McpServers);

/// <summary>
/// Separate risk tiers for MCP servers (contract section 3). A package with several servers takes the most
/// restrictive: <c>local</c> over <c>external-remote</c> over <c>internal-remote</c>.
/// </summary>
public static class TrustTiers
{
    public const string InternalRemote = "internal-remote";
    public const string ExternalRemote = "external-remote";
    public const string Local = "local";

    public static string? Of(IReadOnlyCollection<McpServerFacts> servers, McpOptions options)
    {
        if (servers.Count == 0)
        {
            return null;
        }

        if (servers.Any(server => !server.Remote))
        {
            return Local;
        }

        return servers.All(server => IsInternal(server.Url, options)) ? InternalRemote : ExternalRemote;
    }

    /// <summary>Whether a remote URL's host matches <c>Mcp:AllowedRemoteDomains</c>: <c>*.contoso.internal</c> any subdomain, a bare name that host.</summary>
    public static bool IsInternal(string? url, McpOptions options)
    {
        if (!Uri.TryCreate(url, UriKind.Absolute, out var uri) || uri.Scheme != Uri.UriSchemeHttps)
        {
            return false;
        }

        var host = uri.IdnHost.ToLowerInvariant();
        return options.AllowedRemoteDomains.Select(pattern => pattern.Trim().ToLowerInvariant()).Any(pattern =>
            pattern.StartsWith("*.", StringComparison.Ordinal) ? host.EndsWith(pattern[1..], StringComparison.Ordinal) : host == pattern);
    }
}
