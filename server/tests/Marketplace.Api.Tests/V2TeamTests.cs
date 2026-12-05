using System.Net;
using System.Net.Http.Json;
using System.Text.Json;
using Marketplace.Api.Data;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.DependencyInjection;

namespace Marketplace.Api.Tests;

/// <summary>Teams, their roles and AD group bindings, bundles that grant their team's packages, and scoped tokens.</summary>
public sealed partial class V2ApiTests
{
    [Fact]
    public async Task Team_roles_decide_who_publishes_and_who_manages()
    {
        using var owner = factory.ClientFor("TEST\\rbac-owner");
        using var member = factory.ClientFor("TEST\\rbac-member");
        using var publisher = factory.ClientFor("TEST\\rbac-pub");
        await CreateTeamAsync(owner, "rbac", "RBAC");

        Assert.Equal(HttpStatusCode.OK, (await owner.PutAsJsonAsync($"{Api}/teams/rbac/members", new { account = "TEST\\rbac-member", role = "member" }, Json, Ct)).StatusCode);
        Assert.Equal(HttpStatusCode.OK, (await owner.PutAsJsonAsync($"{Api}/teams/rbac/members", new { account = "rbac-pub@test.contoso.com", role = "publisher" }, Json, Ct)).StatusCode);

        await PublishAsync(member, "rbac", "tool", SamplePackages.SkillPackage("rbac", "tool"), expected: HttpStatusCode.Forbidden);
        await PublishAsync(publisher, "rbac", "tool", SamplePackages.SkillPackage("rbac", "tool"));
        Assert.Equal(HttpStatusCode.Forbidden, (await publisher.PutAsJsonAsync($"{Api}/teams/rbac/members", new { account = "TEST\\someone", role = "member" }, Json, Ct)).StatusCode);

        var me = await publisher.GetFromJsonAsync<JsonElement>($"{Api}/me", Json, Ct);
        var team = me.GetProperty("teams").EnumerateArray().Single(candidate => candidate.GetProperty("namespace").GetString() == "rbac");
        Assert.Equal("publisher", team.GetProperty("role").GetString());

        var view = await owner.GetFromJsonAsync<JsonElement>($"{Api}/teams/rbac", Json, Ct);
        Assert.Equal(
            ["TEST\\rbac-member member", "TEST\\rbac-owner owner", "TEST\\rbac-pub publisher"],
            view.GetProperty("members").EnumerateArray().Select(item => $"{item.GetProperty("account").GetString()} {item.GetProperty("role").GetString()}").Order());

        // The last owner can't step down.
        Assert.Equal(HttpStatusCode.Conflict, (await owner.PutAsJsonAsync($"{Api}/teams/rbac/members", new { account = "TEST\\rbac-owner", role = "member" }, Json, Ct)).StatusCode);
        Assert.Equal(HttpStatusCode.NoContent, (await owner.DeleteAsync($"{Api}/teams/rbac/members?account=rbac-pub", Ct)).StatusCode);
        await PublishAsync(publisher, "rbac", "tool", SamplePackages.SkillPackage("rbac", "tool", "Changed."), expected: HttpStatusCode.Forbidden);
    }

    [Fact]
    public async Task An_ad_group_binding_makes_its_members_team_members()
    {
        using var owner = factory.ClientFor("TEST\\grp-owner");
        using var writer = factory.ClientFor("TEST\\grp-writer", "Skill Writers", "Everyone");
        await CreateTeamAsync(owner, "grp", "Group Team");
        await PublishAsync(writer, "grp", "notes", SamplePackages.SkillPackage("grp", "notes"), expected: HttpStatusCode.Forbidden);

        Assert.Equal(HttpStatusCode.OK, (await owner.PutAsJsonAsync($"{Api}/teams/grp/groups", new { group = "skill writers", role = "publisher" }, Json, Ct)).StatusCode);
        await PublishAsync(writer, "grp", "notes", SamplePackages.SkillPackage("grp", "notes"));
        var me = await writer.GetFromJsonAsync<JsonElement>($"{Api}/me", Json, Ct);
        Assert.Contains(me.GetProperty("teams").EnumerateArray(), team => team.GetProperty("namespace").GetString() == "grp" && team.GetProperty("role").GetString() == "publisher");

        // A direct membership and a binding: the higher role wins.
        Assert.Equal(HttpStatusCode.OK, (await owner.PutAsJsonAsync($"{Api}/teams/grp/members", new { account = "TEST\\grp-writer", role = "member" }, Json, Ct)).StatusCode);
        await PublishAsync(writer, "grp", "notes", SamplePackages.SkillPackage("grp", "notes", "Still publishing."));

        Assert.Equal(HttpStatusCode.NoContent, (await owner.DeleteAsync($"{Api}/teams/grp/groups/Skill%20Writers", Ct)).StatusCode);
        await PublishAsync(writer, "grp", "notes", SamplePackages.SkillPackage("grp", "notes", "Not any more."), expected: HttpStatusCode.Forbidden);
    }

    [Fact]
    public async Task A_bundle_with_grantTeamItems_shares_its_teams_private_packages()
    {
        using var owner = factory.ClientFor("TEST\\grant-owner");
        using var friend = factory.ClientFor("TEST\\grant-friend");
        using var stranger = factory.ClientFor("TEST\\grant-stranger");
        await CreateTeamAsync(owner, "grant", "Grant Team", visibility: "private");
        await PublishAsync(owner, "grant", "tool", SamplePackages.SkillPackage("grant", "tool"));
        Assert.DoesNotContain("grant/tool", await CatalogIdsAsync(friend));

        Assert.Equal(HttpStatusCode.OK, (await owner.PutAsJsonAsync($"{Api}/bundles/grant/kit", new { name = "Kit", members = new[] { "grant/tool" } }, Json, Ct)).StatusCode);
        Assert.Equal(HttpStatusCode.OK, (await owner.PutAsJsonAsync($"{Api}/access/grant/kit", new { visibility = "private", users = new[] { "TEST\\grant-friend" } }, Json, Ct)).StatusCode);
        // The bundle reaches the friend, but nothing in it does, so the catalog leaves it out and the owner is warned.
        Assert.DoesNotContain("grant/kit", await CatalogIdsAsync(friend, "bundles"));
        Assert.DoesNotContain("grant/tool", await CatalogIdsAsync(friend));
        var check = await owner.GetFromJsonAsync<JsonElement>($"{Api}/bundles/grant/kit/access-check", Json, Ct);
        Assert.Equal("grant/tool", check.GetProperty("warnings").EnumerateArray().Single().GetProperty("member").GetString());

        Assert.Equal(HttpStatusCode.OK, (await owner.PutAsJsonAsync($"{Api}/bundles/grant/kit", new { name = "Kit", members = new[] { "grant/tool" }, grantTeamItems = true }, Json, Ct)).StatusCode);
        Assert.Contains("grant/kit", await CatalogIdsAsync(friend, "bundles"));
        var granted = await CatalogEntryAsync(friend, "grant/tool");
        Assert.NotNull(granted);
        Assert.True(granted.Value.GetProperty("sharedWithYou").GetBoolean());
        Assert.Equal(HttpStatusCode.OK, (await friend.GetAsync($"{Api}/packages/grant/tool/versions/1.0.0/archive", Ct)).StatusCode);
        Assert.Empty((await owner.GetFromJsonAsync<JsonElement>($"{Api}/bundles/grant/kit/access-check", Json, Ct)).GetProperty("warnings").EnumerateArray());

        Assert.DoesNotContain("grant/kit", await CatalogIdsAsync(stranger, "bundles"));
        Assert.DoesNotContain("grant/tool", await CatalogIdsAsync(stranger));
        Assert.Equal(HttpStatusCode.NotFound, (await stranger.GetAsync($"{Api}/packages/grant/tool/versions/1.0.0/archive", Ct)).StatusCode);
    }

    [Fact]
    public async Task Team_owners_issue_scoped_tokens_that_can_be_revoked()
    {
        using var owner = factory.ClientFor("TEST\\tok-owner");
        using var other = factory.ClientFor("TEST\\tok-other");
        await CreateTeamAsync(owner, "tok", "Tokens", visibility: "private");
        await PublishAsync(owner, "tok", "one", SamplePackages.SkillPackage("tok", "one"));
        await PublishAsync(owner, "tok", "two", SamplePackages.SkillPackage("tok", "two"));
        Assert.Equal(HttpStatusCode.OK, (await owner.PutAsJsonAsync($"{Api}/bundles/tok/pair", new { name = "Pair", members = new[] { "tok/one" } }, Json, Ct)).StatusCode);

        // The team is private, so to anyone outside it there is no such team.
        Assert.Equal(HttpStatusCode.NotFound, (await other.PostAsJsonAsync($"{Api}/tokens", new { @namespace = "tok", scope = "publish", name = "ci" }, Json, Ct)).StatusCode);
        Assert.Equal(HttpStatusCode.OK, (await owner.PutAsJsonAsync($"{Api}/teams/tok/members", new { account = "TEST\\tok-other", role = "publisher" }, Json, Ct)).StatusCode);
        Assert.Equal(HttpStatusCode.Forbidden, (await other.PostAsJsonAsync($"{Api}/tokens", new { @namespace = "tok", scope = "publish", name = "ci" }, Json, Ct)).StatusCode);
        Assert.Equal(HttpStatusCode.UnprocessableEntity, (await owner.PostAsJsonAsync($"{Api}/tokens", new { @namespace = "tok", scope = "publish", name = "ci", bundle = "tok/pair" }, Json, Ct)).StatusCode);

        var created = await owner.PostAsJsonAsync($"{Api}/tokens", new { @namespace = "tok", scope = "publish", name = "ci" }, Json, Ct);
        Assert.Equal(HttpStatusCode.Created, created.StatusCode);
        var publishToken = await created.Content.ReadFromJsonAsync<JsonElement>(Json, Ct);
        var secret = publishToken.GetProperty("token").GetString()!;
        Assert.StartsWith("ap_pub_", secret);
        using (var scope = factory.Services.CreateScope())
        {
            var stored = await scope.ServiceProvider.GetRequiredService<MarketplaceDbContext>().ApiTokens.SingleAsync(token => token.Id == publishToken.GetProperty("id").GetInt32(), Ct);
            Assert.Equal(Convert.ToHexStringLower(System.Security.Cryptography.SHA256.HashData(System.Text.Encoding.UTF8.GetBytes(secret))), stored.Hash);
            Assert.DoesNotContain(secret, stored.Prefix + stored.Hash);
        }

        using var pipeline = factory.ClientForToken(secret);
        var me = await pipeline.GetFromJsonAsync<JsonElement>($"{Api}/me", Json, Ct);
        Assert.Equal("publish", me.GetProperty("token").GetProperty("scope").GetString());
        var published = await PublishAsync(pipeline, "tok", "three", SamplePackages.SkillPackage("tok", "three"));
        Assert.Equal("1.0.0", published.GetProperty("version").GetString());
        await PublishAsync(pipeline, "pubone", "elsewhere", SamplePackages.SkillPackage("pubone", "elsewhere"), expected: HttpStatusCode.Forbidden);
        Assert.Equal(HttpStatusCode.Forbidden, (await pipeline.PutAsJsonAsync($"{Api}/teams/tok/members", new { account = "TEST\\x", role = "owner" }, Json, Ct)).StatusCode);

        // A read token narrowed to a bundle sees only what the bundle holds.
        var read = await (await owner.PostAsJsonAsync($"{Api}/tokens", new { @namespace = "tok", scope = "read", name = "kiosk", bundle = "tok/pair" }, Json, Ct)).Content.ReadFromJsonAsync<JsonElement>(Json, Ct);
        Assert.StartsWith("ap_read_", read.GetProperty("token").GetString());
        using var kiosk = factory.ClientForToken(read.GetProperty("token").GetString()!);
        var visible = await CatalogIdsAsync(kiosk);
        Assert.Contains("tok/one", visible);
        Assert.DoesNotContain("tok/two", visible);
        Assert.Equal(["tok/pair"], await CatalogIdsAsync(kiosk, "bundles"));
        await PublishAsync(kiosk, "tok", "four", SamplePackages.SkillPackage("tok", "four"), expected: HttpStatusCode.Forbidden);

        var listed = await owner.GetFromJsonAsync<JsonElement>($"{Api}/tokens?namespace=tok", Json, Ct);
        Assert.Equal(["ci", "kiosk"], listed.EnumerateArray().Select(token => token.GetProperty("name").GetString()).Order());
        Assert.DoesNotContain(secret, listed.GetRawText());

        Assert.Equal(HttpStatusCode.NoContent, (await owner.DeleteAsync($"{Api}/tokens/{publishToken.GetProperty("id").GetInt32()}", Ct)).StatusCode);
        Assert.Equal(HttpStatusCode.Unauthorized, (await pipeline.GetAsync($"{Api}/me", Ct)).StatusCode);
        using var forged = factory.ClientForToken("ap_pub_not-a-real-token");
        Assert.Equal(HttpStatusCode.Unauthorized, (await forged.GetAsync($"{Api}/me", Ct)).StatusCode);
    }

    private static async Task CreateTeamAsync(HttpClient owner, string ns, string displayName, string visibility = "public")
    {
        var response = await owner.PostAsJsonAsync($"{Api}/teams", new { @namespace = ns, displayName, visibility }, Json, Ct);
        Assert.True(response.StatusCode == HttpStatusCode.Created, await response.Content.ReadAsStringAsync(Ct));
    }
}
