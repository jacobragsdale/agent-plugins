using System.Net;
using System.Net.Http.Json;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Marketplace.Api.Tests;

/// <summary>Repository publishing from CI, Cowork exports, feedback, and usage reporting.</summary>
public sealed partial class V2ApiTests
{
    [Fact]
    public async Task A_pipeline_publishes_a_repository_with_provenance_and_prunes_what_it_removed()
    {
        using var owner = factory.ClientFor("TEST\\repo-owner");
        using var pipeline = factory.ClientForMachine(new Dictionary<string, object> { ["repository"] = "contoso/skills" });
        await CreateTeamAsync(owner, "repo", "Repo Team");
        var files = new Dictionary<string, string>
        {
            ["README.md"] = "# Our skills\n",
            ["skills/review/SKILL.md"] = "---\nname: review\ndescription: Reviews a change against the checklist.\nmetadata:\n  tags: [checklist]\n---\n\nFollow the checklist.\n",
            ["skills/review/checklist.md"] = "- Tests pass\n",
            ["skills/notes/SKILL.md"] = SamplePackages.Skill("notes", "Takes meeting notes."),
        };

        // Until an owner names the pipeline, it can't publish.
        using (var form = RepositoryForm(files, dryRun: true))
        {
            Assert.Equal(HttpStatusCode.Forbidden, (await pipeline.PostAsync($"{Api}/namespaces/repo/publish-repo", form, Ct)).StatusCode);
        }

        Assert.Equal(HttpStatusCode.OK, (await owner.PutAsJsonAsync($"{Api}/teams/repo/oidc-publishers", new { subject = "github:contoso/skills" }, Json, Ct)).StatusCode);
        using (var form = RepositoryForm(files, dryRun: true))
        {
            var plan = await ReadReportAsync(await pipeline.PostAsync($"{Api}/namespaces/repo/publish-repo", form, Ct), HttpStatusCode.OK);
            Assert.Equal(["notes would-publish 1.0.0", "review would-publish 1.0.0"], Actions(plan));
            Assert.DoesNotContain(factory.Store.Paths, path => path.StartsWith("repo/", StringComparison.Ordinal));
        }

        using (var form = RepositoryForm(files))
        {
            var report = await ReadReportAsync(await pipeline.PostAsync($"{Api}/namespaces/repo/publish-repo", form, Ct), HttpStatusCode.OK);
            Assert.Equal(["notes published 1.0.0", "review published 1.0.0"], Actions(report));
        }

        var review = await owner.GetFromJsonAsync<JsonElement>($"{Api}/packages/repo/review", Json, Ct);
        Assert.True(review.GetProperty("managedByGit").GetBoolean());
        Assert.Contains("checklist", review.GetProperty("tags").EnumerateArray().Select(tag => tag.GetString()));
        var provenance = review.GetProperty("provenance");
        Assert.Equal("https://git.contoso.internal/contoso/skills", provenance.GetProperty("sourceRepoUrl").GetString());
        Assert.Equal("main", provenance.GetProperty("sourceBranch").GetString());
        Assert.Equal("skills/review", provenance.GetProperty("sourcePath").GetString());
        Assert.Equal("0123456789abcdef0123456789abcdef01234567", provenance.GetProperty("sourceCommit").GetString());
        Assert.Equal("github:contoso/skills", review.GetProperty("versions")[0].GetProperty("publishedBy").GetString());

        // Git owns it now: a hand publish is refused until someone detaches it.
        await PublishAsync(owner, "repo", "review", SamplePackages.SkillPackage("repo", "review"), expected: HttpStatusCode.Conflict);

        // A rerun changes nothing; an edit goes out as the next patch, reported in Markdown for the job summary.
        files["skills/review/checklist.md"] = "- Tests pass\n- Docs updated\n";
        using (var form = RepositoryForm(files, commit: "1111111111111111111111111111111111111111"))
        {
            using var request = new HttpRequestMessage(HttpMethod.Post, $"{Api}/namespaces/repo/publish-repo") { Content = form };
            request.Headers.Accept.ParseAdd("text/markdown");
            var response = await pipeline.SendAsync(request, Ct);
            var markdown = await response.Content.ReadAsStringAsync(Ct);
            Assert.True(response.StatusCode == HttpStatusCode.OK, markdown);
            Assert.StartsWith("### repo: published 1, 1 unchanged", markdown);
            Assert.Contains("1.0.0 → 1.0.1", markdown);
            Assert.Contains("`skills/review/checklist.md`", markdown);
        }

        // A skill gone from the repository is reported, then archived with prune.
        files.Remove("skills/notes/SKILL.md");
        using (var form = RepositoryForm(files))
        {
            var report = await ReadReportAsync(await pipeline.PostAsync($"{Api}/namespaces/repo/publish-repo", form, Ct), HttpStatusCode.OK);
            Assert.Equal("notes reported", Removed(report));
        }

        Assert.Contains("repo/notes", await CatalogIdsAsync(owner));
        using (var form = RepositoryForm(files, prune: true))
        {
            var report = await ReadReportAsync(await pipeline.PostAsync($"{Api}/namespaces/repo/publish-repo", form, Ct), HttpStatusCode.OK);
            Assert.Equal("notes archived", Removed(report));
        }

        Assert.DoesNotContain("repo/notes", await CatalogIdsAsync(owner));

        // One broken skill holds the whole repository back.
        files["skills/broken/SKILL.md"] = "# No header\n";
        files["skills/review/checklist.md"] = "- A third version\n";
        using (var form = RepositoryForm(files))
        {
            var report = await ReadReportAsync(await pipeline.PostAsync($"{Api}/namespaces/repo/publish-repo", form, Ct), HttpStatusCode.UnprocessableEntity);
            Assert.Contains(report.GetProperty("packages").EnumerateArray(), package => package.GetProperty("action").GetString() == "failed" && package.GetProperty("path").GetString() == "skills/broken");
            Assert.DoesNotContain(report.GetProperty("packages").EnumerateArray(), package => package.GetProperty("action").GetString() == "published");
        }

        Assert.Equal(HttpStatusCode.NoContent, (await owner.PostAsync($"{Api}/packages/repo/review/detach-git", null, Ct)).StatusCode);
        await PublishAsync(owner, "repo", "review", SamplePackages.SkillPackage("repo", "review"));
    }

    [Fact]
    public async Task An_mcp_document_in_a_repository_is_published_as_its_own_package()
    {
        using var owner = factory.ClientFor("TEST\\mcprepo");
        var files = new Dictionary<string, string>
        {
            ["mcp/warehouse.json"] = """{ "$schema": "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json", "mcpServers": { "warehouse": { "type": "streamable-http", "url": "https://warehouse.contoso.internal/mcp" } } }""",
            ["skills/stock/SKILL.md"] = SamplePackages.Skill("stock", "Checks stock levels."),
        };
        using var form = RepositoryForm(files);
        var report = await ReadReportAsync(await owner.PostAsync($"{Api}/namespaces/mcprepo/publish-repo", form, Ct), HttpStatusCode.OK);
        Assert.Equal(["stock published 1.0.0", "warehouse published 1.0.0"], Actions(report));
        var warehouse = await CatalogEntryAsync(owner, "mcprepo/warehouse");
        Assert.Equal("mcp", warehouse?.GetProperty("kind").GetString());
        Assert.Equal("internal-remote", warehouse?.GetProperty("trustTier").GetString());
        Assert.Equal("mcp/warehouse.json", warehouse?.GetProperty("provenance").GetProperty("sourcePath").GetString());
    }

    [Fact]
    public async Task A_package_and_a_bundle_export_as_cowork_plugins()
    {
        using var owner = factory.ClientFor("TEST\\cowork");
        await PublishAsync(owner, "cowork", "helper", SamplePackages.SkillAndMcpPackage("cowork", "helper", "Helps with the database."));
        await PublishAsync(owner, "cowork", "greeter", SamplePackages.SkillPackage("cowork", "greeter"));

        var response = await owner.GetAsync($"{Api}/packages/cowork/helper/export/cowork", Ct);
        Assert.Equal(HttpStatusCode.OK, response.StatusCode);
        Assert.Equal("cowork-helper-cowork.zip", response.Content.Headers.ContentDisposition?.FileNameStar ?? response.Content.Headers.ContentDisposition?.FileName);
        var entries = Entries(await response.Content.ReadAsByteArrayAsync(Ct));
        Assert.Equal([".claude-plugin/plugin.json", ".mcp.json", "skills/cowork-helper/SKILL.md"], entries.Keys.Order(StringComparer.Ordinal));
        var plugin = JsonNode.Parse(entries[".claude-plugin/plugin.json"])!;
        Assert.Equal("cowork-helper", plugin["name"]!.GetValue<string>());
        Assert.Equal("1.0.0", plugin["version"]!.GetValue<string>());
        Assert.Contains("name: cowork-helper\n", Encoding.UTF8.GetString(entries["skills/cowork-helper/SKILL.md"]));
        var server = JsonNode.Parse(entries[".mcp.json"])!["mcpServers"]!["cowork-database"]!;
        Assert.Equal("https://db.contoso.example/mcp", server["url"]!.GetValue<string>());
        Assert.Equal("Bearer ${DB_TOKEN}", server["headers"]!["Authorization"]!.GetValue<string>());

        Assert.Equal(HttpStatusCode.OK, (await owner.PutAsJsonAsync($"{Api}/bundles/cowork/everything", new { name = "Everything", members = new[] { "cowork/helper", "cowork/greeter" } }, Json, Ct)).StatusCode);
        var bundle = Entries(await owner.GetByteArrayAsync($"{Api}/bundles/cowork/everything/export/cowork", Ct));
        Assert.Contains("skills/cowork-greeter/SKILL.md", bundle.Keys);
        Assert.Contains("skills/cowork-helper/SKILL.md", bundle.Keys);
        Assert.Equal("cowork-everything", JsonNode.Parse(bundle[".claude-plugin/plugin.json"])!["name"]!.GetValue<string>());
    }

    [Fact]
    public async Task Feedback_reaches_the_publishers_and_the_sender_hears_when_it_is_resolved()
    {
        using var owner = factory.ClientFor("TEST\\fb-owner");
        using var user = factory.ClientFor("TEST\\fb-user");
        using var other = factory.ClientFor("TEST\\fb-other");
        await PublishAsync(owner, "fb-owner", "tool", SamplePackages.SkillPackage("fb-owner", "tool"));

        var body = new { kind = "bug", text = "It crashes on empty input.", context = new { version = "1.0.0", app = "claude-code", password = "hunter2" } };
        var created = await user.PostAsJsonAsync($"{Api}/packages/fb-owner/tool/feedback", body, Json, Ct);
        Assert.Equal(HttpStatusCode.Created, created.StatusCode);
        var id = (await created.Content.ReadFromJsonAsync<JsonElement>(Json, Ct)).GetProperty("id").GetInt64();
        // A retry files it once.
        Assert.Equal(id, (await (await user.PostAsJsonAsync($"{Api}/packages/fb-owner/tool/feedback", body, Json, Ct)).Content.ReadFromJsonAsync<JsonElement>(Json, Ct)).GetProperty("id").GetInt64());
        Assert.Equal(HttpStatusCode.UnprocessableEntity, (await user.PostAsJsonAsync($"{Api}/packages/fb-owner/tool/feedback", new { kind = "rant", text = "x" }, Json, Ct)).StatusCode);

        var seen = (await owner.GetFromJsonAsync<JsonElement>($"{Api}/packages/fb-owner/tool/feedback", Json, Ct)).EnumerateArray().Single();
        Assert.Equal("bug", seen.GetProperty("kind").GetString());
        Assert.Equal("claude-code", seen.GetProperty("context").GetProperty("app").GetString());
        Assert.False(seen.GetProperty("context").TryGetProperty("password", out _));
        Assert.Contains("It crashes on empty input.", (await owner.GetFromJsonAsync<JsonElement>($"{Api}/notifications", Json, Ct)).GetRawText());
        Assert.Single((await user.GetFromJsonAsync<JsonElement>($"{Api}/packages/fb-owner/tool/feedback", Json, Ct)).EnumerateArray());
        Assert.Empty((await other.GetFromJsonAsync<JsonElement>($"{Api}/packages/fb-owner/tool/feedback", Json, Ct)).EnumerateArray());

        Assert.Equal(HttpStatusCode.NotFound, (await other.PatchAsJsonAsync($"{Api}/feedback/{id}", new { status = "resolved" }, Json, Ct)).StatusCode);
        Assert.True((await owner.PatchAsJsonAsync($"{Api}/feedback/{id}", new { status = "resolved" }, Json, Ct)).IsSuccessStatusCode);
        Assert.Contains("feedback", (await user.GetFromJsonAsync<JsonElement>($"{Api}/notifications", Json, Ct)).GetRawText(), StringComparison.OrdinalIgnoreCase);
        var detail = await other.GetFromJsonAsync<JsonElement>($"{Api}/packages/fb-owner/tool", Json, Ct);
        Assert.Equal(1, detail.GetProperty("feedback").GetProperty("resolved").GetInt32());
    }

    [Fact]
    public async Task Usage_rollups_and_environments_reach_the_metrics()
    {
        using var person = factory.ClientFor("TEST\\ev-user");
        await PublishAsync(person, "ev-user", "tool", SamplePackages.SkillPackage("ev-user", "tool"));
        var now = DateTimeOffset.UtcNow;
        var batch = new
        {
            events = new object[]
            {
                new { kind = "heartbeat", occurredAt = now, clientVersion = "2.0.0", device = "pc-1", environment = "WSL", installed = new[] { "ev-user/tool" } },
                new { kind = "install", occurredAt = now, clientVersion = "2.0.0", packageId = "ev-user/tool", version = "1.0.0" },
                new { kind = "mcp_usage", server = "ev-user/tool", tool = "query", app = "claude-code", environment = "wsl", calls = 5, errors = new Dictionary<string, int> { ["timeout"] = 2 }, p50Ms = 40, p95Ms = 120, day = DateOnly.FromDateTime(now.UtcDateTime) },
            },
        };
        var accepted = await (await person.PostAsJsonAsync($"{Api}/events", batch, Json, Ct)).Content.ReadFromJsonAsync<JsonElement>(Json, Ct);
        Assert.Equal(3, accepted.GetProperty("accepted").GetInt32());

        // A pipeline's bridge reports usage, and only usage.
        using var bridge = factory.ClientForMachine(new Dictionary<string, object> { ["repository"] = "contoso/agents" });
        var machine = new
        {
            events = new object[]
            {
                new { kind = "mcp_usage", server = "ev-user/tool", tool = "query", app = "ci-agent", environment = "linux-container", calls = 3, day = DateOnly.FromDateTime(now.UtcDateTime) },
                new { kind = "heartbeat", occurredAt = now, clientVersion = "2.0.0", device = "runner" },
            },
        };
        var machineResult = await (await bridge.PostAsJsonAsync($"{Api}/events", machine, Json, Ct)).Content.ReadFromJsonAsync<JsonElement>(Json, Ct);
        Assert.Equal(1, machineResult.GetProperty("accepted").GetInt32());
        Assert.Single(machineResult.GetProperty("problems").EnumerateArray());

        // A second report for the same day replaces the first rather than adding to it.
        var again = new { events = new object[] { new { kind = "mcp_usage", server = "ev-user/tool", tool = "query", app = "claude-code", environment = "wsl", calls = 7, errors = new Dictionary<string, int> { ["timeout"] = 3 }, day = DateOnly.FromDateTime(now.UtcDateTime) } } };
        Assert.Equal(HttpStatusCode.Accepted, (await person.PostAsJsonAsync($"{Api}/events", again, Json, Ct)).StatusCode);

        using var scraper = factory.CreateClient();
        var metrics = await scraper.GetStringAsync("/metrics", Ct);
        Assert.Contains("agent_plugins_mcp_calls_total{server=\"ev-user/tool\",tool=\"query\",app=\"claude-code\",environment=\"wsl\"} 7", metrics);
        Assert.Contains("agent_plugins_mcp_calls_total{server=\"ev-user/tool\",tool=\"query\",app=\"ci-agent\",environment=\"linux-container\"} 3", metrics);
        Assert.Contains("agent_plugins_mcp_errors_total{server=\"ev-user/tool\",error=\"timeout\"} 3", metrics);
        Assert.Contains("agent_plugins_installs_total{package=\"ev-user/tool\"", metrics);
        Assert.Contains("agent_plugins_active_users{environment=\"wsl\"}", metrics);

        using var admin = factory.ClientFor("TEST\\admin");
        var summary = await admin.GetFromJsonAsync<JsonElement>($"{Api}/admin/summary", Json, Ct);
        Assert.True(summary.GetProperty("environments").GetProperty("wsl").GetInt32() >= 1);
        var me = await person.GetFromJsonAsync<JsonElement>($"{Api}/me", Json, Ct);
        Assert.Equal("wsl", me.GetProperty("app").GetProperty("environment").GetString());
    }

    private static async Task<JsonElement> ReadReportAsync(HttpResponseMessage response, HttpStatusCode expected)
    {
        var body = await response.Content.ReadAsStringAsync(Ct);
        Assert.True(response.StatusCode == expected, $"{response.StatusCode}: {body}");
        return JsonDocument.Parse(body).RootElement.Clone();
    }

    private static string[] Actions(JsonElement report) =>
        [.. report.GetProperty("packages").EnumerateArray().Select(package => $"{package.GetProperty("packageId").GetString()} {package.GetProperty("action").GetString()} {package.GetProperty("version").GetString()}")];

    private static string Removed(JsonElement report) =>
        string.Join(", ", report.GetProperty("removed").EnumerateArray().Select(item => $"{item.GetProperty("packageId").GetString()} {item.GetProperty("action").GetString()}"));
}
