using System.Net;
using Marketplace.Api.Data;
using Marketplace.Api.Packages;
using Microsoft.AspNetCore.Hosting;
using Microsoft.EntityFrameworkCore;
using Microsoft.EntityFrameworkCore.Infrastructure;
using Microsoft.EntityFrameworkCore.Migrations;
using Npgsql;

namespace Marketplace.Api.Tests;

/// <summary>
/// The V2 migration against a database shaped like a running V1 marketplace: every account spelling becomes one user,
/// archive paths survive exactly, approvals move to versions, and the result matches the model the code expects.
/// </summary>
public sealed class V1UpgradeTests(MarketplaceApiFactory factory) : IClassFixture<MarketplaceApiFactory>
{
    private const string LastV1Migration = "20260926214907_FleetAndFeedback";

    private static CancellationToken Ct => TestContext.Current.CancellationToken;

    [Fact]
    public async Task V1_rows_migrate_to_users_roles_and_per_version_approval()
    {
        var connection = await factory.CreateDatabaseAsync("v1_upgrade");
        await using (var v1 = Context(connection))
        {
            await v1.GetService<IMigrator>().MigrateAsync(LastV1Migration, Ct);
        }

        await ExecuteAsync(connection, SeedV1);
        await using (var upgraded = Context(connection))
        {
            await upgraded.Database.MigrateAsync(Ct);
        }

        await using var db = Context(connection);
        var users = await db.Users.AsNoTracking().ToDictionaryAsync(user => user.Key, Ct);
        Assert.Equal(["corp\\bob", "corp\\carol", "corp\\jane", "corp\\mallory", "europe\\dave"], users.Keys.Order(StringComparer.Ordinal));
        var jane = users["corp\\jane"];
        var bob = users["corp\\bob"];
        Assert.Equal("Jane Doe", jane.DisplayName);
        Assert.Equal("jane", jane.Namespace);
        Assert.Null(bob.Namespace);

        var publishers = await db.Publishers.AsNoTracking().ToDictionaryAsync(publisher => publisher.Namespace, Ct);
        Assert.Equal(jane.Id, publishers["jane"].OwnerUserId);
        Assert.Null(publishers["team-a"].OwnerUserId);
        Assert.Equal(PublisherKind.Personal, publishers["orphan"].Kind);

        // bob and CORP\bob are one member; the pipeline became a namespace publisher.
        var members = await db.TeamMembers.AsNoTracking().Where(member => member.Namespace == "team-a").ToListAsync(Ct);
        Assert.Equal([(jane.Id, TeamRole.Owner), (bob.Id, TeamRole.Publisher)], members.OrderBy(member => member.UserId != jane.Id).Select(member => (member.UserId, member.Role)));
        Assert.Equal(["github:contoso/skills"], await db.NamespacePublishers.Where(publisher => publisher.Namespace == "team-a").Select(publisher => publisher.Subject).ToListAsync(Ct));

        var versions = await db.PackageVersions.AsNoTracking().Include(version => version.Package).ToListAsync(Ct);
        string Path(string id, string version) => versions.Single(candidate => candidate.Package.CanonicalId == id && candidate.Version == version).StoragePath;
        McpApproval Approval(string id, string version) => versions.Single(candidate => candidate.Package.CanonicalId == id && candidate.Version == version).McpApproval;
        Assert.Equal("jane/greet/1.0.0.zip", Path("jane/greet", "1.0.0"));
        Assert.Equal("jane/greet/1.0.1.0123456789ab.alt.zip", Path("jane/greet", "1.0.1"));
        Assert.Equal(McpApproval.NotRequired, Approval("jane/greet", "1.0.1"));
        Assert.Equal(McpApproval.Approved, Approval("team-a/db", "1.0.0"));
        Assert.Equal(McpApproval.Pending, Approval("team-a/db", "1.0.1"));
        Assert.Equal(McpApproval.Approved, Approval("team-a/legacy", "2.0.0"));
        Assert.Equal(McpApproval.Pending, Approval("team-a/legacy", "1.0.0"));
        Assert.Equal(McpApproval.Rejected, Approval("team-a/declined", "1.0.0"));
        Assert.Equal("Use the approved image.", versions.Single(version => version.Package.CanonicalId == "team-a/declined").McpReviewNote);

        var db100 = versions.Single(version => version.Package.CanonicalId == "team-a/db" && version.Version == "1.0.0");
        Assert.Equal("CORP\\admin", db100.McpReviewedBy);
        var server = McpServerFacts.FromJson(db100.McpServersJson).Single();
        Assert.Equal(("database", "stdio", "npx", "node"), (server.Name, server.Transport, server.Command, server.Runtime));
        Assert.Equal(["DB_TOKEN"], server.Env.Select(env => env.Name));
        Assert.Equal("mcp/database.json", server.Path);
        var greet = versions.Single(version => version.Package.CanonicalId == "jane/greet" && version.Version == "1.0.0");
        Assert.Equal([("greet", "greet/skills/greet")], SkillFacts.FromJson(greet.SkillsJson).Select(skill => (skill.Name, skill.Path)));

        // Problem reports stay with the admins; feedback moved to the publishers.
        var report = await db.Reports.AsNoTracking().Include(item => item.Package).SingleAsync(Ct);
        Assert.Equal(("jane/greet", bob.Id), (report.Package.CanonicalId, report.ReporterUserId));
        var feedback = await db.Feedback.AsNoTracking().SingleAsync(Ct);
        Assert.Equal((FeedbackKind.Improvement, FeedbackStatus.Open, bob.Id, "Add a farewell."), (feedback.Kind, feedback.Status, feedback.SubmittedByUserId, feedback.Text));

        // Two spellings of one person's install and heartbeat are one row each.
        Assert.Equal(jane.Id, (await db.Events.AsNoTracking().SingleAsync(Ct)).UserId);
        var heartbeat = await db.Heartbeats.AsNoTracking().SingleAsync(Ct);
        Assert.Equal(("pc-1", "2.0.0"), (heartbeat.Device, heartbeat.ClientVersion));
        Assert.Equal(bob.Id, (await db.Notifications.AsNoTracking().SingleAsync(Ct)).UserId);
        Assert.Equal(users["corp\\mallory"].Id, (await db.Blocks.AsNoTracking().SingleAsync(Ct)).UserId);
        Assert.Equal(
            [bob.Id, users["corp\\carol"].Id],
            (await db.AccessRuleUsers.Where(user => user.Target == "jane/greet").Select(user => user.UserId).ToListAsync(Ct)).Order());

        await using (var check = new NpgsqlConnection(connection))
        {
            await check.OpenAsync(Ct);
            await using var command = new NpgsqlCommand("""
                SELECT (SELECT count(*) FROM information_schema.tables WHERE table_schema = 'public' AND table_name IN ('People', 'Links', 'Suggestions', 'NamespaceArchives', '__V2Accounts', '__V2Keys'))
                     + (SELECT count(*) FROM pg_proc WHERE proname LIKE 'marketplace_%')
                """, check);
            Assert.Equal(0L, await command.ExecuteScalarAsync(Ct));
        }

        // The upgraded database serves V2: a version kept under ….alt.zip downloads from exactly there.
        var alt = SamplePackages.SkillPackage("jane", "greet", "The second release.");
        await factory.Store.PutAsync("jane/greet/1.0.1.0123456789ab.alt.zip", alt, Ct);
        await using var upgradedApi = factory.WithWebHostBuilder(builder => builder.UseSetting("ConnectionStrings:Marketplace", connection));
        using var client = upgradedApi.CreateClient();
        client.DefaultRequestHeaders.Add("X-Dev-User", "jane@corp.contoso.com");
        var download = await client.GetAsync("/api/v2/packages/jane/greet/versions/1.0.1/archive", Ct);
        Assert.Equal(HttpStatusCode.OK, download.StatusCode);
        Assert.Equal(alt, await download.Content.ReadAsByteArrayAsync(Ct));
        Assert.Equal(HttpStatusCode.OK, (await client.GetAsync("/api/v2/catalog", Ct)).StatusCode);
    }

    [Fact]
    public async Task A_migrated_database_has_exactly_the_schema_of_a_new_one()
    {
        var migrated = await factory.CreateDatabaseAsync("schema_migrated");
        await using (var db = Context(migrated))
        {
            await db.GetService<IMigrator>().MigrateAsync(LastV1Migration, Ct);
        }

        await ExecuteAsync(migrated, SeedV1);
        await using (var db = Context(migrated))
        {
            await db.Database.MigrateAsync(Ct);
        }

        var created = await factory.CreateDatabaseAsync("schema_created");
        await using (var db = Context(created))
        {
            await db.Database.EnsureCreatedAsync(Ct);
        }

        var expected = await SchemaAsync(created);
        var actual = await SchemaAsync(migrated);
        var differences = expected.Except(actual).Select(line => "missing  " + line)
            .Concat(actual.Except(expected).Select(line => "extra    " + line))
            .Order(StringComparer.Ordinal)
            .ToArray();
        Assert.True(differences.Length == 0, string.Join('\n', differences));
    }

    private static MarketplaceDbContext Context(string connection) =>
        new(new DbContextOptionsBuilder<MarketplaceDbContext>().UseNpgsql(connection).Options);

    private static async Task ExecuteAsync(string connection, string sql)
    {
        await using var npgsql = new NpgsqlConnection(connection);
        await npgsql.OpenAsync(Ct);
        await using var command = new NpgsqlCommand(sql, npgsql);
        await command.ExecuteNonQueryAsync(Ct);
    }

    /// <summary>Columns, constraints, and indexes, one line each, without the migrations history.</summary>
    private static async Task<HashSet<string>> SchemaAsync(string connection)
    {
        await using var npgsql = new NpgsqlConnection(connection);
        await npgsql.OpenAsync(Ct);
        await using var command = new NpgsqlCommand("""
            SELECT 'column ' || table_name || '.' || column_name || ' ' || data_type || coalesce('(' || character_maximum_length || ')', '')
                   || ' null=' || is_nullable || ' default=' || coalesce(column_default, '') || ' identity=' || coalesce(identity_generation, '')
            FROM information_schema.columns WHERE table_schema = 'public' AND table_name <> '__EFMigrationsHistory'
            UNION ALL
            SELECT 'constraint ' || c.conrelid::regclass::text || ' ' || c.conname || ' ' || pg_get_constraintdef(c.oid)
            FROM pg_constraint c JOIN pg_namespace n ON n.oid = c.connamespace
            WHERE n.nspname = 'public' AND c.conrelid::regclass::text <> '"__EFMigrationsHistory"'
            UNION ALL
            SELECT 'index ' || indexdef FROM pg_indexes WHERE schemaname = 'public' AND tablename <> '__EFMigrationsHistory'
            UNION ALL
            SELECT 'table ' || table_name FROM information_schema.tables WHERE table_schema = 'public' AND table_name <> '__EFMigrationsHistory'
            """, npgsql);
        var lines = new HashSet<string>(StringComparer.Ordinal);
        await using var reader = await command.ExecuteReaderAsync(Ct);
        while (await reader.ReadAsync(Ct))
        {
            lines.Add(reader.GetString(0));
        }

        return lines;
    }

    /// <summary>
    /// A V1 marketplace in miniature: one person under three spellings, a bare username, a pipeline team member,
    /// approved, re-gated, legacy-approved, and declined MCP servers, a version stored under an alt path, both kinds of
    /// report, a share list, and the tables V2 drops.
    /// </summary>
    private const string SeedV1 = """
        INSERT INTO "People" ("Account", "DisplayName", "LastSeenAt") VALUES
            ('CORP\Jane', 'Jane Doe', '2026-09-01T00:00:00Z'),
            ('bob', 'Bob', '2026-08-01T00:00:00Z');
        INSERT INTO "Publishers" ("Namespace", "Account", "DisplayName", "FirstSeenAt", "Kind", "LastPublishedAt") VALUES
            ('jane', 'CORP\Jane', 'Jane Doe', '2026-01-01T00:00:00Z', 'Personal', '2026-09-01T00:00:00Z'),
            ('team-a', 'CORP\Jane', 'Team A', '2026-01-02T00:00:00Z', 'Team', '2026-09-01T00:00:00Z'),
            ('dave', 'EUROPE\dave', 'Dave', '2026-01-03T00:00:00Z', 'Personal', '2026-01-03T00:00:00Z');
        INSERT INTO "TeamMembers" ("Namespace", "Account", "IsOwner", "JoinedAt") VALUES
            ('team-a', 'CORP\Jane', true, '2026-01-02T00:00:00Z'),
            ('team-a', 'bob', false, '2026-01-03T00:00:00Z'),
            ('team-a', 'CORP\bob', false, '2026-01-04T00:00:00Z'),
            ('team-a', 'github:contoso/skills', false, '2026-01-05T00:00:00Z');
        INSERT INTO "Packages" ("Id", "Namespace", "PackageId", "Name", "Description", "Tags", "CreatedAt", "UpdatedAt", "RevokedByAdmin", "McpApprovedAt", "McpApprovedBy", "McpApprovedSpec", "McpDeclineNote") OVERRIDING SYSTEM VALUE VALUES
            (1, 'jane', 'greet', 'Greet', 'Says hello.', '{greeting}', '2026-01-01T00:00:00Z', '2026-09-01T00:00:00Z', false, NULL, NULL, NULL, NULL),
            (2, 'team-a', 'db', 'Database', 'Queries the database.', '{}', '2026-01-01T00:00:00Z', '2026-09-01T00:00:00Z', false,
                '2026-02-01T00:00:00Z', 'CORP\admin', '[{"name":"database","transport":"stdio","command":"npx","args":["db-server"],"url":null}]', NULL),
            (3, 'team-a', 'legacy', 'Legacy', 'Approved before specs.', '{}', '2026-01-01T00:00:00Z', '2026-09-01T00:00:00Z', false,
                '2026-02-01T00:00:00Z', 'CORP\admin', 'sha256:abc', NULL),
            (4, 'team-a', 'declined', 'Declined', 'Declined by an admin.', '{}', '2026-01-01T00:00:00Z', '2026-09-01T00:00:00Z', false,
                NULL, NULL, NULL, 'Use the approved image.'),
            (5, 'orphan', 'thing', 'Thing', 'Its namespace has no row.', '{}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', false, NULL, NULL, NULL, NULL);
        SELECT setval(pg_get_serial_sequence('"Packages"', 'Id'), 5);
        INSERT INTO "PackageVersions" ("PackageId", "Version", "ArchiveDigest", "SizeBytes", "StoragePath", "ManifestJson", "McpServersJson", "ComponentKinds", "Tags", "PublishedAt", "PublishedBy", "Yanked") VALUES
            (1, '1.0.0', 'aa', 10, 'jane/greet/1.0.0.zip', '{"id":"greet","components":[{"kind":"skill","path":"greet/skills/greet"}]}', NULL, '{skill}', '{}', '2026-01-01T00:00:00Z', 'CORP\Jane', false),
            (1, '1.0.1', 'ab', 10, 'jane/greet/1.0.1.0123456789ab.alt.zip', '{"id":"greet","components":[{"kind":"skill","path":"greet/skills/greet"}]}', '[]', '{skill}', '{}', '2026-02-01T00:00:00Z', 'CORP\Jane', false),
            (2, '1.0.0', 'ba', 10, 'team-a/db/1.0.0.zip', '{"components":[{"kind":"skill","path":"db/skills/db"},{"kind":"mcpServer","id":"database","path":"mcp/database.json"}]}',
                '[{"name":"database","transport":"stdio","command":"npx","args":["db-server"],"envNames":["DB_TOKEN"],"url":null,"headerNames":[]}]', '{skill,mcpServer}', '{}', '2026-01-01T00:00:00Z', 'CORP\Jane', false),
            (2, '1.0.1', 'bb', 10, 'team-a/db/1.0.1.zip', '{"components":[{"kind":"mcpServer","id":"database","path":"mcp/database.json"}]}',
                '[{"name":"database","transport":"stdio","command":"uvx","args":["db-server"],"envNames":[],"url":null,"headerNames":[]}]', '{mcpServer}', '{}', '2026-03-01T00:00:00Z', 'CORP\Jane', false),
            (3, '1.0.0', 'ca', 10, 'team-a/legacy/1.0.0.zip', '{"components":[{"kind":"mcpServer","id":"legacy","path":"mcp/legacy.json"}]}',
                '[{"name":"legacy","transport":"sse","command":null,"args":[],"envNames":[],"url":"https://legacy.contoso.internal/sse","headerNames":["X-Key"]}]', '{mcpServer}', '{}', '2026-01-01T00:00:00Z', 'CORP\Jane', false),
            (3, '2.0.0', 'cb', 10, 'team-a/legacy/2.0.0.zip', '{"components":[{"kind":"mcpServer","id":"legacy","path":"mcp/legacy.json"}]}',
                '[{"name":"legacy","transport":"sse","command":null,"args":[],"envNames":[],"url":"https://legacy.contoso.internal/sse2","headerNames":["X-Key"]}]', '{mcpServer}', '{}', '2026-02-01T00:00:00Z', 'CORP\Jane', false),
            (4, '1.0.0', 'da', 10, 'team-a/declined/1.0.0.zip', '{"components":[{"kind":"mcpServer","id":"tool","path":"mcp/tool.json"}]}',
                '[{"name":"tool","transport":"stdio","command":"docker","args":["run","tool"],"envNames":[],"url":null,"headerNames":[]}]', '{mcpServer}', '{}', '2026-01-01T00:00:00Z', 'CORP\Jane', false),
            (5, '1.0.0', 'ea', 10, 'orphan/thing/1.0.0.zip', '{"components":[]}', NULL, '{skill}', '{}', '2026-01-01T00:00:00Z', 'orphan', false);
        INSERT INTO "Bundles" ("Namespace", "BundleId", "Name", "Description", "Members", "CreatedAt", "UpdatedAt", "UpdatedBy") VALUES
            ('team-a', 'kit', 'Kit', '', '{team-a/db}', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z', 'CORP\Jane');
        INSERT INTO "Reports" ("Account", "PackageId", "Kind", "Reason", "CreatedAt") VALUES
            ('CORP\bob', 'jane/greet', 'problem', 'It printed a secret.', '2026-03-01T00:00:00Z'),
            ('bob', 'jane/greet', 'feedback', 'Add a farewell.', '2026-03-02T00:00:00Z'),
            ('CORP\bob', 'gone/package', 'problem', 'For a package since deleted.', '2026-03-03T00:00:00Z');
        INSERT INTO "Events" ("Account", "Kind", "OccurredAt", "ClientVersion", "PackageId", "Version", "Agents", "ReceivedAt") VALUES
            ('CORP\Jane', 'install', '2026-03-01T00:00:00Z', '1.4.0', 'jane/greet', '1.0.0', '{}', '2026-03-01T00:00:00Z'),
            ('jane@corp.contoso.com', 'install', '2026-03-01T00:00:00Z', '1.4.0', 'jane/greet', '1.0.0', '{}', '2026-03-01T00:00:00Z');
        INSERT INTO "Heartbeats" ("Account", "Device", "OccurredAt", "ClientVersion", "OsBuild", "Agents", "Installed", "ChecksJson", "InstalledVersionsJson", "ReceivedAt") VALUES
            ('CORP\Jane', 'pc-1', '2026-03-01T00:00:00Z', '1.4.0', '26100', '{}', '{}', '{}', '{}', '2026-03-01T00:00:00Z'),
            ('jane@corp.contoso.com', 'pc-1', '2026-03-02T00:00:00Z', '2.0.0', '26100', '{}', '{}', '{}', '{}', '2026-03-02T00:00:00Z');
        INSERT INTO "Notifications" ("Account", "Kind", "Text", "CreatedAt") VALUES ('CORP\bob', 'report.resolved', 'Resolved.', '2026-03-04T00:00:00Z');
        INSERT INTO "Blocks" ("Account", "BlockedBy", "BlockedAt") VALUES ('CORP\mallory', 'CORP\admin', '2026-03-05T00:00:00Z');
        INSERT INTO "AccessRules" ("Target", "Visibility", "Users", "Teams", "Groups", "UpdatedAt", "UpdatedBy") VALUES
            ('jane/greet', 'Private', '{bob,"CORP\\carol"}', '{}', '{}', '2026-03-01T00:00:00Z', 'CORP\Jane');
        INSERT INTO "Links" ("Code", "Kind", "Target", "CreatedAt", "CreatedBy") VALUES ('abc123', 'share', 'jane/greet', '2026-03-01T00:00:00Z', 'CORP\Jane');
        INSERT INTO "NamespaceArchives" ("Namespace", "Bytes", "Digest", "GeneratedAt", "PackageCount") VALUES ('jane', '\x00', 'aa', '2026-03-01T00:00:00Z', 1);
        """;
}
