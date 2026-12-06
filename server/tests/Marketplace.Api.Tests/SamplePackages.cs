using System.IO.Compression;
using System.Net.Http.Headers;
using System.Text;

namespace Marketplace.Api.Tests;

public static class SamplePackages
{
    public static byte[] SkillPackage(string ns, string packageId, string description = "Says hello when asked to greet someone.", string? extraFile = null)
    {
        var manifest = $$"""
            {
              "version": 2,
              "source": { "id": "{{ns}}", "name": "{{ns}}", "description": "Test packages." },
              "packages": [
                {
                  "id": "{{packageId}}",
                  "name": "{{packageId}} skill",
                  "description": "{{description}}",
                  "components": [ { "kind": "skill", "path": "skills/{{packageId}}" } ]
                }
              ]
            }
            """;
        var skill = $"""
            ---
            name: {packageId}
            description: {description}
            ---

            # {packageId}

            Reply with a friendly greeting.
            """;
        var files = new Dictionary<string, string>
        {
            ["agent-plugins.json"] = manifest,
            [$"skills/{packageId}/SKILL.md"] = skill,
        };
        if (extraFile is not null)
        {
            files[$"skills/{packageId}/{extraFile}"] = "extra content\n";
        }

        return Zip(files);
    }

    /// <summary>A skill plus a remote MCP server on an external host, which waits for admin review when public.</summary>
    public static byte[] SkillAndMcpPackage(string ns, string packageId, string description, string endpoint = "https://db.contoso.example/mcp")
    {
        var manifest = $$"""
            {
              "version": 2,
              "source": { "id": "{{ns}}", "name": "{{ns}}", "description": "Test packages." },
              "packages": [
                {
                  "id": "{{packageId}}",
                  "name": "{{packageId}} with a server",
                  "description": "{{description}}",
                  "components": [
                    { "kind": "skill", "id": "{{packageId}}", "path": "skills/{{packageId}}" },
                    { "kind": "mcpServer", "id": "database", "path": "mcp/database.json" }
                  ]
                }
              ]
            }
            """;
        return Zip(new Dictionary<string, string>
        {
            ["agent-plugins.json"] = manifest,
            [$"skills/{packageId}/SKILL.md"] = $"---\nname: {packageId}\ndescription: {description}\n---\n\nUse the database server.\n",
            ["mcp/database.json"] = $$"""{ "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json", "mcpServers": { "database": { "type": "streamable-http", "url": "{{endpoint}}", "headers": { "Authorization": "Bearer ${DB_TOKEN}" } } } }""",
        });
    }

    /// <summary>A disallowed local stdio MCP server, used to verify publish refuses it.</summary>
    public static byte[] StdioMcpPackage(string ns, string packageId)
    {
        var manifest = $$"""
            {
              "version": 2,
              "source": { "id": "{{ns}}", "name": "{{ns}}", "description": "Test packages." },
              "packages": [
                {
                  "id": "{{packageId}}",
                  "components": [{ "kind": "mcpServer", "id": "database", "path": "mcp/database.json" }]
                }
              ]
            }
            """;
        return Zip(new Dictionary<string, string>
        {
            ["agent-plugins.json"] = manifest,
            ["mcp/database.json"] = """{ "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json", "mcpServers": { "database": { "type": "stdio", "command": "uvx", "args": ["db-mcp"] } } }""",
        });
    }

    /// <summary>A skill plus a remote MCP server at <paramref name="url"/>, which sends its token in a header.</summary>
    public static byte[] RemoteMcpPackage(string ns, string packageId, string url)
    {
        var manifest = $$"""
            {
              "version": 2,
              "source": { "id": "{{ns}}", "name": "{{ns}}", "description": "Test packages." },
              "packages": [
                {
                  "id": "{{packageId}}",
                  "name": "{{packageId}} remote",
                  "description": "Talks to a hosted server.",
                  "components": [
                    { "kind": "skill", "id": "{{packageId}}", "path": "skills/{{packageId}}" },
                    { "kind": "mcpServer", "id": "hosted", "path": "mcp/hosted.json" }
                  ]
                }
              ]
            }
            """;
        return Zip(new Dictionary<string, string>
        {
            ["agent-plugins.json"] = manifest,
            [$"skills/{packageId}/SKILL.md"] = Skill(packageId, "Use the hosted server."),
            ["mcp/hosted.json"] = $$"""{ "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json", "mcpServers": { "hosted": { "type": "streamable-http", "url": "{{url}}", "headers": { "Authorization": "Bearer ${HOSTED_TOKEN}" } } } }""",
        });
    }

    /// <summary>A skill with <paramref name="extraFiles"/> small files beside its SKILL.md, for the size limits.</summary>
    public static byte[] ManyFilesPackage(string ns, string packageId, int extraFiles)
    {
        var files = new Dictionary<string, string>
        {
            ["agent-plugins.json"] = $$"""{ "version": 2, "source": { "id": "{{ns}}", "name": "{{ns}}", "description": "Test packages." }, "packages": [ { "id": "{{packageId}}", "name": "{{packageId}}", "description": "Many files.", "components": [ { "kind": "skill", "path": "skills/{{packageId}}" } ] } ] }""",
            [$"skills/{packageId}/SKILL.md"] = Skill(packageId, "Has many files."),
        };
        for (var index = 0; index < extraFiles; index++)
        {
            files[$"skills/{packageId}/data/{index}.txt"] = "x";
        }

        return Zip(files);
    }

    public static byte[] Zip(IReadOnlyDictionary<string, string> files, string prefix = "")
    {
        using var output = new MemoryStream();
        using (var zip = new ZipArchive(output, ZipArchiveMode.Create, leaveOpen: true))
        {
            foreach (var (name, content) in files)
            {
                var entry = zip.CreateEntry(prefix + name);
                using var stream = entry.Open();
                stream.Write(Encoding.UTF8.GetBytes(content));
            }
        }

        return output.ToArray();
    }

    public static string Skill(string name, string description) =>
        $"---\nname: {name}\ndescription: {description}\n---\n\nFollow these steps.\n";

    /// <summary>A publish upload; without <paramref name="version"/> the server takes the next patch.</summary>
    public static MultipartFormDataContent PublishForm(byte[] archive, string? version = null, string? tags = null, string? changelog = null, bool dryRun = false)
    {
        var form = new MultipartFormDataContent();
        var file = new ByteArrayContent(archive);
        file.Headers.ContentType = new MediaTypeHeaderValue("application/zip");
        form.Add(file, "archive", "package.zip");
        if (version is not null)
        {
            form.Add(new StringContent(version), "version");
        }

        if (dryRun)
        {
            form.Add(new StringContent("true"), "dryRun");
        }

        if (tags is not null)
        {
            form.Add(new StringContent(tags), "tags");
        }

        if (changelog is not null)
        {
            form.Add(new StringContent(changelog), "changelog");
        }

        return form;
    }
}
