using System.Net;
using System.Net.Http.Json;
using System.Text.Json;

namespace Marketplace.Api.Tests;

/// <summary>What publishers hear back: problem reports on their packages, the team feedback inbox, and the counts on <c>me</c>.</summary>
public sealed partial class V2ApiTests
{
    [Fact]
    public async Task Publishers_list_and_resolve_problem_reports_on_their_packages()
    {
        using var owner = factory.ClientFor("TEST\\inbox-owner");
        using var publisher = factory.ClientFor("TEST\\inbox-pub");
        using var member = factory.ClientFor("TEST\\inbox-member");
        using var reporter = factory.ClientFor("TEST\\inbox-reporter");
        using var admin = factory.ClientFor("TEST\\admin");
        await CreateTeamAsync(owner, "inbox", "Inbox Team");
        Assert.Equal(HttpStatusCode.OK, (await owner.PutAsJsonAsync($"{Api}/teams/inbox/members", new { account = "TEST\\inbox-pub", role = "publisher" }, Json, Ct)).StatusCode);
        Assert.Equal(HttpStatusCode.OK, (await owner.PutAsJsonAsync($"{Api}/teams/inbox/members", new { account = "TEST\\inbox-member", role = "member" }, Json, Ct)).StatusCode);
        await PublishAsync(owner, "inbox", "alpha", SamplePackages.SkillPackage("inbox", "alpha"));
        await PublishAsync(owner, "inbox", "beta", SamplePackages.SkillPackage("inbox", "beta"));

        Assert.Equal(HttpStatusCode.Accepted, (await reporter.PostAsJsonAsync($"{Api}/packages/inbox/alpha/reports", new { reason = "It prints a token." }, Json, Ct)).StatusCode);
        Assert.Equal(HttpStatusCode.Accepted, (await reporter.PostAsJsonAsync($"{Api}/packages/inbox/beta/reports", new { reason = "It links to malware." }, Json, Ct)).StatusCode);
        Assert.Equal(2, (await MeAsync(publisher)).GetProperty("reportsWaiting").GetInt32());

        var reports = await publisher.GetFromJsonAsync<JsonElement>($"{Api}/packages/inbox/alpha/reports", Json, Ct);
        var report = reports.EnumerateArray().Single();
        Assert.Equal("inbox/alpha", report.GetProperty("packageId").GetString());
        Assert.Equal("TEST\\inbox-reporter", report.GetProperty("account").GetString());
        Assert.Equal("It prints a token.", report.GetProperty("reason").GetString());
        Assert.Equal(JsonValueKind.Null, report.GetProperty("resolvedAt").ValueKind);
        var id = report.GetProperty("id").GetInt64();

        // A plain member or the reporter neither lists nor resolves them, and can't tell the report exists.
        Assert.Equal(HttpStatusCode.Forbidden, (await member.GetAsync($"{Api}/packages/inbox/alpha/reports", Ct)).StatusCode);
        Assert.Equal(HttpStatusCode.Forbidden, (await reporter.GetAsync($"{Api}/packages/inbox/alpha/reports", Ct)).StatusCode);
        Assert.Equal(HttpStatusCode.NotFound, (await member.PostAsJsonAsync($"{Api}/reports/{id}/resolve", new { note = "No." }, Json, Ct)).StatusCode);
        Assert.Equal(HttpStatusCode.NotFound, (await reporter.PostAsync($"{Api}/reports/{id}/resolve", null, Ct)).StatusCode);

        Assert.Equal(HttpStatusCode.NoContent, (await publisher.PostAsJsonAsync($"{Api}/reports/{id}/resolve", new { note = "Removed the debug print in 1.0.1." }, Json, Ct)).StatusCode);
        var resolved = (await owner.GetFromJsonAsync<JsonElement>($"{Api}/packages/inbox/alpha/reports", Json, Ct)).EnumerateArray().Single();
        Assert.Equal("TEST\\inbox-pub", resolved.GetProperty("resolvedBy").GetString());
        Assert.Equal("Removed the debug print in 1.0.1.", resolved.GetProperty("note").GetString());
        Assert.Contains("Removed the debug print in 1.0.1.", (await reporter.GetFromJsonAsync<JsonElement>($"{Api}/notifications", Json, Ct)).GetRawText());
        Assert.Equal(1, (await MeAsync(publisher)).GetProperty("reportsWaiting").GetInt32());

        // Resolving twice is harmless; admins keep their own route, and see every package's reports.
        Assert.Equal(HttpStatusCode.NoContent, (await publisher.PostAsync($"{Api}/reports/{id}/resolve", null, Ct)).StatusCode);
        var beta = (await admin.GetFromJsonAsync<JsonElement>($"{Api}/packages/inbox/beta/reports", Json, Ct)).EnumerateArray().Single().GetProperty("id").GetInt64();
        Assert.Equal(HttpStatusCode.NoContent, (await admin.PostAsync($"{Api}/admin/reports/{beta}/resolve", null, Ct)).StatusCode);
        Assert.Equal(0, (await MeAsync(owner)).GetProperty("reportsWaiting").GetInt32());
    }

    [Fact]
    public async Task A_team_reads_its_feedback_in_one_inbox_page_by_page()
    {
        using var owner = factory.ClientFor("TEST\\fbteam-owner");
        using var publisher = factory.ClientFor("TEST\\fbteam-pub");
        using var member = factory.ClientFor("TEST\\fbteam-member");
        using var user = factory.ClientFor("TEST\\fbteam-user");
        await CreateTeamAsync(owner, "fbteam", "Feedback Team");
        Assert.Equal(HttpStatusCode.OK, (await owner.PutAsJsonAsync($"{Api}/teams/fbteam/members", new { account = "TEST\\fbteam-pub", role = "publisher" }, Json, Ct)).StatusCode);
        Assert.Equal(HttpStatusCode.OK, (await owner.PutAsJsonAsync($"{Api}/teams/fbteam/members", new { account = "TEST\\fbteam-member", role = "member" }, Json, Ct)).StatusCode);
        await PublishAsync(owner, "fbteam", "alpha", SamplePackages.SkillPackage("fbteam", "alpha"));
        await PublishAsync(owner, "fbteam", "beta", SamplePackages.SkillPackage("fbteam", "beta"));

        var sent = new List<long>();
        foreach (var (packageId, kind, text) in new[] { ("alpha", "bug", "First."), ("beta", "improvement", "Second."), ("alpha", "improvement", "Third.") })
        {
            var created = await user.PostAsJsonAsync($"{Api}/packages/fbteam/{packageId}/feedback", new { kind, text }, Json, Ct);
            Assert.Equal(HttpStatusCode.Created, created.StatusCode);
            sent.Add((await created.Content.ReadFromJsonAsync<JsonElement>(Json, Ct)).GetProperty("id").GetInt64());
        }

        Assert.Equal(3, (await MeAsync(publisher)).GetProperty("openFeedback").GetInt32());
        Assert.Equal(0, (await MeAsync(member)).GetProperty("openFeedback").GetInt32());
        Assert.Equal(0, (await MeAsync(user)).GetProperty("openFeedback").GetInt32());

        var first = await publisher.GetFromJsonAsync<JsonElement>($"{Api}/teams/fbteam/feedback?limit=2", Json, Ct);
        Assert.Equal(["Third.", "Second."], first.GetProperty("items").EnumerateArray().Select(item => item.GetProperty("text").GetString()));
        Assert.Equal("fbteam/alpha", first.GetProperty("items")[0].GetProperty("packageId").GetString());
        var next = first.GetProperty("nextBefore").GetInt64();
        var second = await publisher.GetFromJsonAsync<JsonElement>($"{Api}/teams/fbteam/feedback?limit=2&before={next}", Json, Ct);
        Assert.Equal(["First."], second.GetProperty("items").EnumerateArray().Select(item => item.GetProperty("text").GetString()));
        Assert.Equal(JsonValueKind.Null, second.GetProperty("nextBefore").ValueKind);

        Assert.True((await owner.PatchAsJsonAsync($"{Api}/feedback/{sent[1]}", new { status = "resolved" }, Json, Ct)).IsSuccessStatusCode);
        var open = await owner.GetFromJsonAsync<JsonElement>($"{Api}/teams/fbteam/feedback?status=open", Json, Ct);
        Assert.Equal([sent[2], sent[0]], open.GetProperty("items").EnumerateArray().Select(item => item.GetProperty("id").GetInt64()));
        var closed = await owner.GetFromJsonAsync<JsonElement>($"{Api}/teams/fbteam/feedback?status=resolved", Json, Ct);
        Assert.Equal("resolved", closed.GetProperty("items").EnumerateArray().Single().GetProperty("status").GetString());
        Assert.Equal(2, (await MeAsync(owner)).GetProperty("openFeedback").GetInt32());

        Assert.Equal(HttpStatusCode.Forbidden, (await member.GetAsync($"{Api}/teams/fbteam/feedback", Ct)).StatusCode);
        Assert.Equal(HttpStatusCode.NotFound, (await user.GetAsync($"{Api}/teams/fbteam/feedback", Ct)).StatusCode);
        Assert.Equal(HttpStatusCode.UnprocessableEntity, (await owner.GetAsync($"{Api}/teams/fbteam/feedback?status=closed", Ct)).StatusCode);
        Assert.Equal(HttpStatusCode.UnprocessableEntity, (await owner.GetAsync($"{Api}/teams/fbteam/feedback?limit=0", Ct)).StatusCode);
    }

    private static async Task<JsonElement> MeAsync(HttpClient client) =>
        await client.GetFromJsonAsync<JsonElement>($"{Api}/me", Json, Ct);
}
