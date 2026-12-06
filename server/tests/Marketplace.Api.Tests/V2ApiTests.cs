using System.IO.Compression;
using System.Net;
using System.Net.Http.Headers;
using System.Net.Http.Json;
using System.Text.Json;
using Marketplace.Api.Data;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.DependencyInjection;

namespace Marketplace.Api.Tests;

/// <summary>The V2 API end to end, against PostgreSQL and the real validator. Each test works in its own namespaces.</summary>
public sealed partial class V2ApiTests(MarketplaceApiFactory factory) : IClassFixture<MarketplaceApiFactory>
{
    private const string Api = "/api/v2";
    private static readonly JsonSerializerOptions Json = new(JsonSerializerDefaults.Web);

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task Health_is_anonymous_and_everything_else_needs_a_caller()
    {
        using var anonymous = factory.CreateClient();
        var health = await anonymous.GetFromJsonAsync<JsonElement>("/api/health", Json, Ct);
        Assert.Equal("2.0.0", health.GetProperty("minimumClientVersion").GetString());
        Assert.Equal(HttpStatusCode.Unauthorized, (await anonymous.GetAsync($"{Api}/me", Ct)).StatusCode);

        using var jane = factory.ClientFor("TEST\\Jane.Doe");
        var me = await jane.GetFromJsonAsync<JsonElement>($"{Api}/me", Json, Ct);
        Assert.Equal("TEST\\Jane.Doe", me.GetProperty("account").GetString());
        Assert.Equal("jane-doe", me.GetProperty("namespace").GetString());
        Assert.False(me.GetProperty("admin").GetBoolean());

        // The same person signing in as jane.doe@test.contoso.com is the same user, with the same namespace.
        using var upn = factory.ClientFor("Jane.Doe@test.contoso.com");
        Assert.Equal("jane-doe", (await upn.GetFromJsonAsync<JsonElement>($"{Api}/me", Json, Ct)).GetProperty("namespace").GetString());
        using var scope = factory.Services.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<MarketplaceDbContext>();
        Assert.Equal(1, await db.Users.CountAsync(user => user.Key == "test\\jane.doe", Ct));
    }

    [Fact]
    public async Task A_v1_client_is_told_to_update()
    {
        using var old = factory.ClientFor("TEST\\old-client");
        old.DefaultRequestHeaders.UserAgent.ParseAdd("agent-plugins/1.4.0");
        var refused = await old.GetAsync($"{Api}/catalog", Ct);
        Assert.Equal((HttpStatusCode)426, refused.StatusCode);
        Assert.Contains("too old", await refused.Content.ReadAsStringAsync(Ct));
        Assert.Equal((HttpStatusCode)426, (await old.GetAsync("/api/catalog", Ct)).StatusCode);

        using var current = factory.ClientFor("TEST\\old-client");
        Assert.Equal(HttpStatusCode.NotFound, (await current.GetAsync("/api/catalog", Ct)).StatusCode);
    }

    [Fact]
    public async Task Publish_lists_the_package_and_serves_its_archive_by_digest()
    {
        using var client = factory.ClientFor("TEST\\pubone");
        var published = await PublishAsync(client, "pubone", "greet", SamplePackages.SkillPackage("pubone", "greet"), tags: "Greeting, demo");
        Assert.Equal("1.0.0", published.GetProperty("version").GetString());
        Assert.Equal("not-required", published.GetProperty("approval").GetString());
        Assert.False(published.GetProperty("waitingForPublicReview").GetBoolean());
        Assert.Contains("pubone/greet/1.0.0.zip", factory.Store.Paths);

        // Without a version, the next patch.
        var next = await PublishAsync(client, "pubone", "greet", SamplePackages.SkillPackage("pubone", "greet", "Says hello, now politely."));
        Assert.Equal("1.0.1", next.GetProperty("version").GetString());

        using var reader = factory.ClientFor("TEST\\reader-one");
        var entry = await CatalogEntryAsync(reader, "pubone/greet");
        Assert.NotNull(entry);
        Assert.Equal("1.0.1", entry.Value.GetProperty("version").GetString());
        Assert.Equal("skill", entry.Value.GetProperty("kind").GetString());
        Assert.Equal(["demo", "greeting"], entry.Value.GetProperty("tags").EnumerateArray().Select(tag => tag.GetString()).Order());
        Assert.Equal("TEST\\pubone", entry.Value.GetProperty("publisher").GetProperty("account").GetString());
        var digest = entry.Value.GetProperty("archiveDigest").GetString();
        var archiveUrl = entry.Value.GetProperty("archiveUrl").GetString()!;
        Assert.EndsWith($"{Api}/packages/pubone/greet/versions/1.0.1/archive", archiveUrl);

        var download = await reader.GetAsync($"{Api}/packages/pubone/greet/versions/1.0.1/archive", Ct);
        Assert.Equal(HttpStatusCode.OK, download.StatusCode);
        Assert.Equal($"\"{digest}\"", download.Headers.ETag?.Tag);
        Assert.Contains("immutable", download.Headers.CacheControl?.ToString());
        var bytes = await download.Content.ReadAsByteArrayAsync(Ct);
        Assert.Equal(digest, Convert.ToHexStringLower(System.Security.Cryptography.SHA256.HashData(bytes)));

        // A client that has it already gets a 304 without the store being read.
        var reads = factory.Store.Reads;
        using (var request = new HttpRequestMessage(HttpMethod.Get, $"{Api}/packages/pubone/greet/versions/1.0.1/archive"))
        {
            request.Headers.IfNoneMatch.ParseAdd($"\"{digest}\"");
            Assert.Equal(HttpStatusCode.NotModified, (await reader.SendAsync(request, Ct)).StatusCode);
        }

        Assert.Equal(reads, factory.Store.Reads);

        // The catalog has a validator too.
        var catalog = await reader.GetAsync($"{Api}/catalog", Ct);
        using (var request = new HttpRequestMessage(HttpMethod.Get, $"{Api}/catalog"))
        {
            request.Headers.IfNoneMatch.Add(catalog.Headers.ETag!);
            Assert.Equal(HttpStatusCode.NotModified, (await reader.SendAsync(request, Ct)).StatusCode);
        }

        var detail = await reader.GetFromJsonAsync<JsonElement>($"{Api}/packages/pubone/greet", Json, Ct);
        Assert.Contains("Reply with a friendly greeting.", detail.GetProperty("readme").GetString());
        Assert.Equal(["1.0.1", "1.0.0"], detail.GetProperty("versions").EnumerateArray().Select(version => version.GetProperty("version").GetString()));
        var files = await reader.GetFromJsonAsync<JsonElement>($"{Api}/packages/pubone/greet/versions/1.0.0/files", Json, Ct);
        Assert.Contains(files.EnumerateArray(), file => file.GetProperty("path").GetString()!.EndsWith("SKILL.md", StringComparison.Ordinal));
    }

    [Fact]
    public async Task Someone_else_cannot_publish_into_a_personal_namespace()
    {
        using var mallory = factory.ClientFor("TEST\\mallory");
        await PublishAsync(mallory, "pubtwo", "greet", SamplePackages.SkillPackage("pubtwo", "greet"), expected: HttpStatusCode.Forbidden);
        using var admin = factory.ClientFor("TEST\\curator");
        var official = await PublishAsync(admin, "official", "onboarding-tips", SamplePackages.SkillPackage("official", "onboarding-tips"));
        Assert.Equal("official/onboarding-tips", official.GetProperty("id").GetString());
    }

    [Fact]
    public async Task A_version_stored_under_an_alt_path_downloads_from_that_path()
    {
        using var client = factory.ClientFor("TEST\\alt-owner");
        await PublishAsync(client, "alt-owner", "notes", SamplePackages.SkillPackage("alt-owner", "notes"), "1.0.0");
        Assert.Equal(HttpStatusCode.NoContent, (await client.DeleteAsync($"{Api}/packages/alt-owner/notes", Ct)).StatusCode);

        // The store keeps a deleted archive's path reserved, so the same version again lands beside it.
        await PublishAsync(client, "alt-owner", "notes", SamplePackages.SkillPackage("alt-owner", "notes", "Takes notes, second try."), "1.0.0");
        using var scope = factory.Services.CreateScope();
        var db = scope.ServiceProvider.GetRequiredService<MarketplaceDbContext>();
        var stored = await db.PackageVersions.Where(version => version.Package.Namespace == "alt-owner").Select(version => version.StoragePath).SingleAsync(Ct);
        Assert.StartsWith("alt-owner/notes/1.0.0.", stored);
        Assert.EndsWith(".alt.zip", stored);

        var download = await client.GetAsync($"{Api}/packages/alt-owner/notes/versions/1.0.0/archive", Ct);
        Assert.Equal(HttpStatusCode.OK, download.StatusCode);
        Assert.Equal(await factory.Store.GetAsync(stored, Ct), await download.Content.ReadAsByteArrayAsync(Ct));
    }

    [Fact]
    public async Task Mcp_servers_wait_for_review_unless_they_are_internal_or_unchanged()
    {
        using var owner = factory.ClientFor("TEST\\mcpdev");
        using var reader = factory.ClientFor("TEST\\mcp-reader");
        using var admin = factory.ClientFor("TEST\\admin");

        var first = await PublishAsync(owner, "mcpdev", "dbtool", SamplePackages.SkillAndMcpPackage("mcpdev", "dbtool", "Queries the database."), "1.0.0");
        Assert.Equal("pending", first.GetProperty("approval").GetString());
        Assert.Equal("external-remote", first.GetProperty("trustTier").GetString());
        Assert.True(first.GetProperty("waitingForPublicReview").GetBoolean());

        // With no reviewed version the public doesn't see the package at all; its publisher does.
        Assert.Null(await CatalogEntryAsync(reader, "mcpdev/dbtool"));
        Assert.Equal(HttpStatusCode.NotFound, (await reader.GetAsync($"{Api}/packages/mcpdev/dbtool/versions/1.0.0/archive", Ct)).StatusCode);
        Assert.Equal("1.0.0", (await CatalogEntryAsync(owner, "mcpdev/dbtool"))?.GetProperty("version").GetString());

        var reviews = await admin.GetFromJsonAsync<JsonElement>($"{Api}/admin/reviews", Json, Ct);
        Assert.Contains(reviews.EnumerateArray(), review => review.GetProperty("id").GetString() == "mcpdev/dbtool");
        Assert.Equal(HttpStatusCode.Forbidden, (await owner.PostAsJsonAsync($"{Api}/admin/reviews/mcpdev/dbtool", new { decision = "approve", version = "1.0.0" }, Json, Ct)).StatusCode);
        Assert.Equal(HttpStatusCode.NoContent, (await admin.PostAsJsonAsync($"{Api}/admin/reviews/mcpdev/dbtool", new { decision = "approve", version = "1.0.0" }, Json, Ct)).StatusCode);
        var approved = await CatalogEntryAsync(reader, "mcpdev/dbtool");
        Assert.Equal("1.0.0", approved?.GetProperty("version").GetString());
        Assert.Equal("external-remote", approved?.GetProperty("trustTier").GetString());
        var server = approved!.Value.GetProperty("mcpServers").EnumerateArray().Single();
        Assert.Equal("https://db.contoso.example/mcp", server.GetProperty("url").GetString());
        Assert.Equal("DB_TOKEN", server.GetProperty("env")[0].GetProperty("name").GetString());

        // The same servers launching the same way need no second review.
        var same = await PublishAsync(owner, "mcpdev", "dbtool", SamplePackages.SkillAndMcpPackage("mcpdev", "dbtool", "Queries the database, faster."));
        Assert.Equal("approved", same.GetProperty("approval").GetString());
        Assert.Equal("1.0.1", (await CatalogEntryAsync(reader, "mcpdev/dbtool"))?.GetProperty("version").GetString());

        // A changed endpoint does, and until then the public keeps the reviewed version.
        var changed = await PublishAsync(owner, "mcpdev", "dbtool", SamplePackages.SkillAndMcpPackage("mcpdev", "dbtool", "Queries the database.", endpoint: "https://db-v2.contoso.example/mcp"));
        Assert.Equal("pending", changed.GetProperty("approval").GetString());
        Assert.Equal("1.0.1", (await CatalogEntryAsync(reader, "mcpdev/dbtool"))?.GetProperty("version").GetString());
        Assert.Equal("1.0.2", (await CatalogEntryAsync(owner, "mcpdev/dbtool"))?.GetProperty("version").GetString());
        Assert.Equal(HttpStatusCode.Forbidden, (await reader.GetAsync($"{Api}/packages/mcpdev/dbtool/versions/1.0.2/archive", Ct)).StatusCode);
        Assert.Equal(HttpStatusCode.OK, (await reader.GetAsync($"{Api}/packages/mcpdev/dbtool/versions/1.0.1/archive", Ct)).StatusCode);

        var rejected = await admin.PostAsJsonAsync($"{Api}/admin/reviews/mcpdev/dbtool", new { decision = "reject", version = "1.0.2", note = "Pin the interpreter." }, Json, Ct);
        Assert.Equal(HttpStatusCode.NoContent, rejected.StatusCode);
        var detail = await owner.GetFromJsonAsync<JsonElement>($"{Api}/packages/mcpdev/dbtool", Json, Ct);
        var latest = detail.GetProperty("versions")[0];
        Assert.Equal("rejected", latest.GetProperty("approval").GetString());
        Assert.Equal("Pin the interpreter.", latest.GetProperty("reviewNote").GetString());
        var notifications = await owner.GetFromJsonAsync<JsonElement>($"{Api}/notifications", Json, Ct);
        Assert.Contains("Pin the interpreter.", notifications.GetRawText());

        // Shared with named people only, it needs no review: they get the newest.
        using var friend = factory.ClientFor("TEST\\mcp-friend");
        Assert.Equal(HttpStatusCode.OK, (await owner.PutAsJsonAsync($"{Api}/access/mcpdev/dbtool", new { visibility = "private", users = new[] { "TEST\\mcp-friend" } }, Json, Ct)).StatusCode);
        var shared = await CatalogEntryAsync(friend, "mcpdev/dbtool");
        Assert.Equal("1.0.2", shared?.GetProperty("version").GetString());
        Assert.True(shared?.GetProperty("sharedWithYou").GetBoolean());
        Assert.Null(await CatalogEntryAsync(reader, "mcpdev/dbtool"));
    }

    [Fact]
    public async Task Remote_servers_are_tiered_by_host_and_internal_ones_need_no_review()
    {
        using var owner = factory.ClientFor("TEST\\remote-dev");
        using var reader = factory.ClientFor("TEST\\remote-reader");
        var internalRemote = await PublishAsync(owner, "remote-dev", "wiki", SamplePackages.RemoteMcpPackage("remote-dev", "wiki", "https://wiki.contoso.internal/mcp"));
        Assert.Equal("approved", internalRemote.GetProperty("approval").GetString());
        Assert.Equal("internal-remote", internalRemote.GetProperty("trustTier").GetString());
        var listed = await CatalogEntryAsync(reader, "remote-dev/wiki");
        Assert.Equal("internal-remote", listed?.GetProperty("trustTier").GetString());
        var hosted = listed!.Value.GetProperty("mcpServers")[0];
        Assert.Equal("streamable-http", hosted.GetProperty("transport").GetString());
        Assert.Equal(["Authorization"], hosted.GetProperty("headerNames").EnumerateArray().Select(name => name.GetString()));

        var external = await PublishAsync(owner, "remote-dev", "weather", SamplePackages.RemoteMcpPackage("remote-dev", "weather", "https://weather.contoso.com/mcp"));
        Assert.Equal("pending", external.GetProperty("approval").GetString());
        Assert.Equal("external-remote", external.GetProperty("trustTier").GetString());
        Assert.Null(await CatalogEntryAsync(reader, "remote-dev/weather"));

        // A dry run reports the same verdict and stores nothing.
        using var form = SamplePackages.PublishForm(SamplePackages.RemoteMcpPackage("remote-dev", "maps", "https://maps.contoso.com/mcp"), dryRun: true);
        var dry = await (await owner.PostAsync($"{Api}/packages/remote-dev/maps/versions", form, Ct)).Content.ReadFromJsonAsync<JsonElement>(Json, Ct);
        Assert.Equal("pending", dry.GetProperty("approval").GetString());
        Assert.Equal("external-remote", dry.GetProperty("trustTier").GetString());
        Assert.DoesNotContain(factory.Store.Paths, path => path.StartsWith("remote-dev/maps/", StringComparison.Ordinal));
    }

    [Fact]
    public async Task An_admins_mcp_server_needs_no_review()
    {
        using var admin = factory.ClientFor("TEST\\admin");
        var published = await PublishAsync(admin, "admin", "ops", SamplePackages.SkillAndMcpPackage("admin", "ops", "Runs operations."));
        Assert.Equal("approved", published.GetProperty("approval").GetString());
    }

    [Fact]
    public async Task Local_stdio_mcp_servers_are_refused_and_scripts_are_flagged()
    {
        using var owner = factory.ClientFor("TEST\\policy-dev");
        using var stdioForm = SamplePackages.PublishForm(SamplePackages.StdioMcpPackage("policy-dev", "localdb"));
        var refused = await owner.PostAsync($"{Api}/packages/policy-dev/localdb/versions", stdioForm, Ct);
        Assert.Equal(HttpStatusCode.UnprocessableEntity, refused.StatusCode);

        var withScript = SamplePackages.SkillPackage("policy-dev", "scripted", extraFile: "scripts/check.py");
        await PublishAsync(owner, "policy-dev", "scripted", withScript);
        var listed = await CatalogEntryAsync(owner, "policy-dev/scripted");
        Assert.True(listed?.GetProperty("hasScripts").GetBoolean());
    }

    private async Task<JsonElement> PublishAsync(HttpClient client, string ns, string packageId, byte[] archive, string? version = null, string? tags = null, HttpStatusCode expected = HttpStatusCode.Created)
    {
        using var form = SamplePackages.PublishForm(archive, version, tags);
        var response = await client.PostAsync($"{Api}/packages/{ns}/{packageId}/versions", form, Ct);
        var body = await response.Content.ReadAsStringAsync(Ct);
        Assert.True(response.StatusCode == expected, $"{response.StatusCode}: {body}");
        return JsonDocument.Parse(body).RootElement.Clone();
    }

    private static async Task<JsonDocument> CatalogAsync(HttpClient client) =>
        JsonDocument.Parse(await client.GetStringAsync($"{Api}/catalog", Ct));

    private static async Task<JsonElement?> CatalogEntryAsync(HttpClient client, string id)
    {
        using var catalog = await CatalogAsync(client);
        foreach (var package in catalog.RootElement.GetProperty("packages").EnumerateArray())
        {
            if (package.GetProperty("id").GetString() == id)
            {
                return package.Clone();
            }
        }

        return null;
    }

    private static async Task<string[]> CatalogIdsAsync(HttpClient client, string list = "packages")
    {
        using var catalog = await CatalogAsync(client);
        return [.. catalog.RootElement.GetProperty(list).EnumerateArray().Select(item => item.GetProperty("id").GetString()!)];
    }

    private static Dictionary<string, byte[]> Entries(byte[] zip)
    {
        using var archive = new ZipArchive(new MemoryStream(zip));
        return archive.Entries.Where(entry => !entry.FullName.EndsWith('/')).ToDictionary(entry => entry.FullName, entry =>
        {
            using var stream = entry.Open();
            using var buffer = new MemoryStream();
            stream.CopyTo(buffer);
            return buffer.ToArray();
        });
    }

    private static MultipartFormDataContent RepositoryForm(IReadOnlyDictionary<string, string> files, bool dryRun = false, bool prune = false, string? commit = null)
    {
        var form = new MultipartFormDataContent();
        var archive = new ByteArrayContent(SamplePackages.Zip(files, "skills-main/"));
        archive.Headers.ContentType = new MediaTypeHeaderValue("application/zip");
        form.Add(archive, "archive", "repository.zip");
        form.Add(new StringContent("https://git.contoso.internal/contoso/skills"), "sourceRepoUrl");
        form.Add(new StringContent("main"), "sourceBranch");
        form.Add(new StringContent(commit ?? "0123456789abcdef0123456789abcdef01234567"), "sourceCommit");
        if (dryRun)
        {
            form.Add(new StringContent("true"), "dryRun");
        }

        if (prune)
        {
            form.Add(new StringContent("true"), "prune");
        }

        return form;
    }
}
