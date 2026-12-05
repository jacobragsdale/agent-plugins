using System;
using Microsoft.EntityFrameworkCore.Migrations;
using Npgsql.EntityFrameworkCore.PostgreSQL.Metadata;

#nullable disable

namespace Marketplace.Api.Data.Migrations
{
    /// <summary>
    /// Agent Plugins V2. Every account spelling in the V1 tables becomes one <c>Users</c> row keyed like
    /// <see cref="Auth.AccountKey"/> (a bare username joins the one domain account with that name), and every table
    /// that named an account names a user id instead, with real foreign keys. Team members get roles; CI identities
    /// move to <c>NamespacePublishers</c>; MCP approval moves from the package to each version; feedback reports
    /// move to <c>Feedback</c>; share links, suggestions, and namespace archives go. Stored archive paths are kept
    /// exactly as they are, <c>….alt.zip</c> included. There is no way back: restore the V1 backup instead.
    /// </summary>
    public partial class V2 : Migration
    {
        /// <inheritdoc />
        protected override void Up(MigrationBuilder migrationBuilder)
        {
            // The same key as AccountKey.Canonical: CORP\jane, jane@corp.contoso.com, and Jane@CORP all become corp\jane.
            migrationBuilder.Sql("""
                CREATE FUNCTION marketplace_account_key(account text) RETURNS text LANGUAGE sql IMMUTABLE AS $$
                    SELECT CASE
                        WHEN s.slash > 0 AND s.slash > 1 THEN lower(split_part(left(s.a, s.slash - 1), '.', 1)) || '\' || lower(substr(s.a, s.slash + 1))
                        WHEN s.slash = 1 THEN lower(substr(s.a, 2))
                        WHEN strpos(s.a, '@') > 1 THEN lower(split_part(substr(s.a, strpos(s.a, '@') + 1), '.', 1)) || '\' || lower(left(s.a, strpos(s.a, '@') - 1))
                        ELSE lower(s.a)
                    END
                    FROM (SELECT btrim(account) AS a, CASE WHEN strpos(btrim(account), '\') > 0 THEN length(btrim(account)) - strpos(reverse(btrim(account)), '\') + 1 ELSE 0 END AS slash) s
                $$;
                """);

            migrationBuilder.CreateTable(
                name: "Users",
                columns: table => new
                {
                    Id = table.Column<int>(type: "integer", nullable: false)
                        .Annotation("Npgsql:ValueGenerationStrategy", NpgsqlValueGenerationStrategy.IdentityByDefaultColumn),
                    Key = table.Column<string>(type: "character varying(256)", maxLength: 256, nullable: false),
                    Account = table.Column<string>(type: "character varying(256)", maxLength: 256, nullable: false),
                    DisplayName = table.Column<string>(type: "character varying(120)", maxLength: 120, nullable: false),
                    Namespace = table.Column<string>(type: "character varying(16)", maxLength: 16, nullable: true),
                    CreatedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false),
                    LastSeenAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: true)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_Users", x => x.Id);
                });

            // Every account any V1 table names, with what People knew about it.
            migrationBuilder.Sql("""
                CREATE TABLE "__V2Accounts" (account text NOT NULL, display text NULL, seen timestamp with time zone NULL);
                INSERT INTO "__V2Accounts" SELECT "Account", "DisplayName", "LastSeenAt" FROM "People";
                INSERT INTO "__V2Accounts" (account) SELECT "Account" FROM "Publishers" WHERE "Kind" = 'Personal';
                INSERT INTO "__V2Accounts" (account) SELECT "Account" FROM "TeamMembers" WHERE strpos("Account", ':') = 0;
                INSERT INTO "__V2Accounts" (account) SELECT DISTINCT "Account" FROM "Events";
                INSERT INTO "__V2Accounts" (account) SELECT "Account" FROM "Heartbeats";
                INSERT INTO "__V2Accounts" (account) SELECT "Account" FROM "Reports";
                INSERT INTO "__V2Accounts" (account) SELECT DISTINCT "Account" FROM "Notifications";
                INSERT INTO "__V2Accounts" (account) SELECT "Account" FROM "Blocks";
                INSERT INTO "__V2Accounts" (account) SELECT unnest("Users") FROM "AccessRules";
                DELETE FROM "__V2Accounts" WHERE btrim(account) = '';

                -- A bare username joins the one domain account with that username, as a sign-in would adopt it.
                CREATE TABLE "__V2Keys" (key text PRIMARY KEY, final text NOT NULL);
                INSERT INTO "__V2Keys" SELECT DISTINCT marketplace_account_key(account), marketplace_account_key(account) FROM "__V2Accounts";
                UPDATE "__V2Keys" bare SET final = (SELECT d.key FROM "__V2Keys" d WHERE strpos(d.key, '\') > 0 AND substr(d.key, strpos(d.key, '\') + 1) = bare.key)
                WHERE strpos(bare.key, '\') = 0
                  AND (SELECT count(*) FROM "__V2Keys" d WHERE strpos(d.key, '\') > 0 AND substr(d.key, strpos(d.key, '\') + 1) = bare.key) = 1;

                INSERT INTO "Users" ("Key", "Account", "DisplayName", "CreatedAt", "LastSeenAt")
                SELECT k.final,
                       left((array_agg(a.account ORDER BY a.seen DESC NULLS LAST, a.account))[1], 256),
                       left(coalesce((array_agg(a.display ORDER BY a.seen DESC NULLS LAST) FILTER (WHERE a.display IS NOT NULL))[1],
                                     substr(k.final, strpos(k.final, '\') + 1)), 120),
                       coalesce(min(a.seen), now()),
                       max(a.seen)
                FROM "__V2Accounts" a JOIN "__V2Keys" k ON k.key = marketplace_account_key(a.account)
                GROUP BY k.final;

                CREATE FUNCTION marketplace_user_id(account text) RETURNS integer LANGUAGE sql STABLE AS $$
                    SELECT u."Id" FROM "__V2Keys" k JOIN "Users" u ON u."Key" = k.final WHERE k.key = marketplace_account_key(account)
                $$;
                """);

            // Publishers: a personal namespace's owner is a user. Namespaces with packages, bundles, or members but no
            // row get one, so every namespace can be a foreign key.
            migrationBuilder.Sql("""
                ALTER TABLE "Publishers" ADD "OwnerUserId" integer NULL;
                ALTER TABLE "Publishers" ADD "StarterKitNamespace" character varying(16) NULL;
                ALTER TABLE "Publishers" ADD "StarterKitBundleId" character varying(64) NULL;
                UPDATE "Publishers" SET "OwnerUserId" = marketplace_user_id("Account") WHERE "Kind" = 'Personal';
                UPDATE "Users" u SET "Namespace" = (
                    SELECT p."Namespace" FROM "Publishers" p WHERE p."OwnerUserId" = u."Id" AND p."Kind" = 'Personal' ORDER BY p."FirstSeenAt", p."Namespace" LIMIT 1);
                DROP INDEX "IX_Publishers_Account";
                ALTER TABLE "Publishers" DROP COLUMN "Account";

                INSERT INTO "Publishers" ("Namespace", "DisplayName", "Kind", "FirstSeenAt", "LastPublishedAt")
                SELECT ns, ns, CASE WHEN ns = 'official' THEN 'Official' WHEN bool_or(team) THEN 'Team' ELSE 'Personal' END, now(), now()
                FROM (
                    SELECT "Namespace" AS ns, false AS team FROM "Packages"
                    UNION ALL SELECT "Namespace", false FROM "Bundles"
                    UNION ALL SELECT "Namespace", true FROM "TeamMembers"
                ) used
                WHERE NOT EXISTS (SELECT 1 FROM "Publishers" p WHERE p."Namespace" = used.ns)
                GROUP BY ns;
                """);

            migrationBuilder.CreateTable(
                name: "NamespacePublishers",
                columns: table => new
                {
                    Namespace = table.Column<string>(type: "character varying(16)", maxLength: 16, nullable: false),
                    Subject = table.Column<string>(type: "character varying(256)", maxLength: 256, nullable: false),
                    AddedBy = table.Column<string>(type: "character varying(256)", maxLength: 256, nullable: false),
                    AddedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_NamespacePublishers", x => new { x.Namespace, x.Subject });
                    table.ForeignKey(
                        name: "FK_NamespacePublishers_Publishers_Namespace",
                        column: x => x.Namespace,
                        principalTable: "Publishers",
                        principalColumn: "Namespace",
                        onDelete: ReferentialAction.Cascade);
                });

            // Team members: CI identities (app:…, github:…) become namespace publishers; people get a role.
            migrationBuilder.Sql("""
                INSERT INTO "NamespacePublishers" ("Namespace", "Subject", "AddedBy", "AddedAt")
                SELECT "Namespace", "Account", 'migration', min("JoinedAt") FROM "TeamMembers" WHERE strpos("Account", ':') > 0
                GROUP BY "Namespace", "Account"
                ON CONFLICT DO NOTHING;
                DELETE FROM "TeamMembers" WHERE strpos("Account", ':') > 0;

                ALTER TABLE "TeamMembers" DROP CONSTRAINT "PK_TeamMembers";
                DROP INDEX IF EXISTS "IX_TeamMembers_Account";
                ALTER TABLE "TeamMembers" ADD "UserId" integer NULL;
                ALTER TABLE "TeamMembers" ADD "Role" character varying(16) NULL;
                UPDATE "TeamMembers" SET "UserId" = marketplace_user_id("Account"), "Role" = CASE WHEN "IsOwner" THEN 'Owner' ELSE 'Publisher' END;
                DELETE FROM "TeamMembers" WHERE "UserId" IS NULL;
                DELETE FROM "TeamMembers" t WHERE t.ctid NOT IN (
                    SELECT DISTINCT ON ("Namespace", "UserId") ctid FROM "TeamMembers" ORDER BY "Namespace", "UserId", "IsOwner" DESC, "JoinedAt");
                ALTER TABLE "TeamMembers" DROP COLUMN "Account";
                ALTER TABLE "TeamMembers" DROP COLUMN "IsOwner";
                ALTER TABLE "TeamMembers" ALTER COLUMN "UserId" SET NOT NULL;
                ALTER TABLE "TeamMembers" ALTER COLUMN "Role" SET NOT NULL;
                ALTER TABLE "TeamMembers" ADD CONSTRAINT "PK_TeamMembers" PRIMARY KEY ("Namespace", "UserId");
                CREATE INDEX "IX_TeamMembers_UserId" ON "TeamMembers" ("UserId");
                """);

            // Events, heartbeats, notifications, and blocks name a user; rows for accounts that never resolve go.
            migrationBuilder.Sql("""
                DROP INDEX "IX_Events_Account_Kind_OccurredAt_PackageId";
                ALTER TABLE "Events" ADD "UserId" integer NULL;
                UPDATE "Events" SET "UserId" = marketplace_user_id("Account");
                DELETE FROM "Events" WHERE "UserId" IS NULL;
                DELETE FROM "Events" e WHERE e."Id" NOT IN (
                    SELECT DISTINCT ON ("UserId", "Kind", "OccurredAt", "PackageId") "Id" FROM "Events" ORDER BY "UserId", "Kind", "OccurredAt", "PackageId", "Id");
                ALTER TABLE "Events" DROP COLUMN "Account";
                ALTER TABLE "Events" ALTER COLUMN "UserId" SET NOT NULL;
                CREATE UNIQUE INDEX "IX_Events_UserId_Kind_OccurredAt_PackageId" ON "Events" ("UserId", "Kind", "OccurredAt", "PackageId");

                ALTER TABLE "Heartbeats" DROP CONSTRAINT "PK_Heartbeats";
                ALTER TABLE "Heartbeats" ADD "UserId" integer NULL;
                ALTER TABLE "Heartbeats" ADD "Environment" character varying(32) NULL;
                UPDATE "Heartbeats" SET "UserId" = marketplace_user_id("Account");
                DELETE FROM "Heartbeats" WHERE "UserId" IS NULL;
                DELETE FROM "Heartbeats" h WHERE h.ctid NOT IN (
                    SELECT DISTINCT ON ("UserId", "Device") ctid FROM "Heartbeats" ORDER BY "UserId", "Device", "OccurredAt" DESC);
                ALTER TABLE "Heartbeats" DROP COLUMN "Account";
                ALTER TABLE "Heartbeats" ALTER COLUMN "UserId" SET NOT NULL;
                ALTER TABLE "Heartbeats" ADD CONSTRAINT "PK_Heartbeats" PRIMARY KEY ("UserId", "Device");

                DROP INDEX "IX_Notifications_Account_Id";
                ALTER TABLE "Notifications" ADD "UserId" integer NULL;
                UPDATE "Notifications" SET "UserId" = marketplace_user_id("Account");
                DELETE FROM "Notifications" WHERE "UserId" IS NULL;
                ALTER TABLE "Notifications" DROP COLUMN "Account";
                ALTER TABLE "Notifications" ALTER COLUMN "UserId" SET NOT NULL;
                CREATE INDEX "IX_Notifications_UserId_Id" ON "Notifications" ("UserId", "Id");

                ALTER TABLE "Blocks" DROP CONSTRAINT "PK_Blocks";
                ALTER TABLE "Blocks" ADD "UserId" integer NULL;
                UPDATE "Blocks" SET "UserId" = marketplace_user_id("Account");
                DELETE FROM "Blocks" WHERE "UserId" IS NULL;
                DELETE FROM "Blocks" b WHERE b.ctid NOT IN (
                    SELECT DISTINCT ON ("UserId") ctid FROM "Blocks" ORDER BY "UserId", "BlockedAt" DESC);
                ALTER TABLE "Blocks" DROP COLUMN "Account";
                ALTER TABLE "Blocks" ALTER COLUMN "UserId" SET NOT NULL;
                ALTER TABLE "Blocks" ADD CONSTRAINT "PK_Blocks" PRIMARY KEY ("UserId");
                """);

            migrationBuilder.CreateTable(
                name: "AccessRuleUsers",
                columns: table => new
                {
                    Target = table.Column<string>(type: "character varying(81)", maxLength: 81, nullable: false),
                    UserId = table.Column<int>(type: "integer", nullable: false)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_AccessRuleUsers", x => new { x.Target, x.UserId });
                    table.ForeignKey(
                        name: "FK_AccessRuleUsers_AccessRules_Target",
                        column: x => x.Target,
                        principalTable: "AccessRules",
                        principalColumn: "Target",
                        onDelete: ReferentialAction.Cascade);
                    table.ForeignKey(
                        name: "FK_AccessRuleUsers_Users_UserId",
                        column: x => x.UserId,
                        principalTable: "Users",
                        principalColumn: "Id",
                        onDelete: ReferentialAction.Cascade);
                });

            migrationBuilder.Sql("""
                INSERT INTO "AccessRuleUsers" ("Target", "UserId")
                SELECT DISTINCT r."Target", marketplace_user_id(entry) FROM "AccessRules" r CROSS JOIN LATERAL unnest(r."Users") entry
                WHERE marketplace_user_id(entry) IS NOT NULL;
                ALTER TABLE "AccessRules" DROP COLUMN "Users";
                """);

            migrationBuilder.CreateTable(
                name: "Feedback",
                columns: table => new
                {
                    Id = table.Column<long>(type: "bigint", nullable: false)
                        .Annotation("Npgsql:ValueGenerationStrategy", NpgsqlValueGenerationStrategy.IdentityByDefaultColumn),
                    PackageId = table.Column<int>(type: "integer", nullable: false),
                    SubmittedByUserId = table.Column<int>(type: "integer", nullable: false),
                    Kind = table.Column<string>(type: "character varying(16)", maxLength: 16, nullable: false),
                    Text = table.Column<string>(type: "character varying(4000)", maxLength: 4000, nullable: false),
                    ContextJson = table.Column<string>(type: "jsonb", nullable: false),
                    Status = table.Column<string>(type: "character varying(16)", maxLength: 16, nullable: false),
                    CreatedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false),
                    ResolvedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: true),
                    ResolvedBy = table.Column<string>(type: "character varying(256)", maxLength: 256, nullable: true)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_Feedback", x => x.Id);
                    table.ForeignKey(
                        name: "FK_Feedback_Packages_PackageId",
                        column: x => x.PackageId,
                        principalTable: "Packages",
                        principalColumn: "Id",
                        onDelete: ReferentialAction.Cascade);
                    table.ForeignKey(
                        name: "FK_Feedback_Users_SubmittedByUserId",
                        column: x => x.SubmittedByUserId,
                        principalTable: "Users",
                        principalColumn: "Id",
                        onDelete: ReferentialAction.Cascade);
                });

            // Reports: feedback goes to its own table for the package's publishers; problems stay for the admins.
            migrationBuilder.Sql("""
                ALTER TABLE "Reports" ADD "ReporterUserId" integer NULL;
                ALTER TABLE "Reports" ADD "PackageRef" integer NULL;
                UPDATE "Reports" r SET "ReporterUserId" = marketplace_user_id(r."Account"),
                    "PackageRef" = (SELECT p."Id" FROM "Packages" p WHERE p."Namespace" || '/' || p."PackageId" = r."PackageId");
                INSERT INTO "Feedback" ("PackageId", "SubmittedByUserId", "Kind", "Text", "ContextJson", "Status", "CreatedAt", "ResolvedAt", "ResolvedBy")
                SELECT "PackageRef", "ReporterUserId", 'Improvement', left("Reason", 4000), '{}'::jsonb,
                       CASE WHEN "ResolvedAt" IS NULL THEN 'Open' ELSE 'Resolved' END, "CreatedAt", "ResolvedAt", "ResolvedBy"
                FROM "Reports" WHERE "Kind" = 'feedback' AND "PackageRef" IS NOT NULL AND "ReporterUserId" IS NOT NULL
                ORDER BY "Id";
                DELETE FROM "Reports" WHERE "Kind" = 'feedback' OR "PackageRef" IS NULL OR "ReporterUserId" IS NULL;
                DROP INDEX "IX_Reports_PackageId";
                ALTER TABLE "Reports" DROP COLUMN "PackageId";
                ALTER TABLE "Reports" DROP COLUMN "Account";
                ALTER TABLE "Reports" DROP COLUMN "Kind";
                ALTER TABLE "Reports" RENAME COLUMN "PackageRef" TO "PackageId";
                ALTER TABLE "Reports" ALTER COLUMN "PackageId" SET NOT NULL;
                ALTER TABLE "Reports" ALTER COLUMN "ReporterUserId" SET NOT NULL;
                CREATE INDEX "IX_Reports_PackageId" ON "Reports" ("PackageId");
                CREATE INDEX "IX_Reports_ReporterUserId" ON "Reports" ("ReporterUserId");
                """);

            // Versions: MCP approval per version, provenance, skills, and servers in the V2 facts shape.
            migrationBuilder.Sql("""
                ALTER TABLE "Packages" ADD "ManagedByGit" boolean NOT NULL DEFAULT FALSE;
                ALTER TABLE "Packages" ADD "DeprecatedAt" timestamp with time zone NULL;
                ALTER TABLE "Packages" ADD "DeprecatedReplacedBy" character varying(81) NULL;
                ALTER TABLE "Packages" ADD "DeprecationMessage" character varying(1024) NULL;
                ALTER TABLE "PackageVersions" ADD "ManagedByGit" boolean NOT NULL DEFAULT FALSE;
                ALTER TABLE "PackageVersions" ADD "McpApproval" character varying(16) NULL;
                ALTER TABLE "PackageVersions" ADD "McpReviewNote" character varying(2048) NULL;
                ALTER TABLE "PackageVersions" ADD "McpReviewedAt" timestamp with time zone NULL;
                ALTER TABLE "PackageVersions" ADD "McpReviewedBy" character varying(256) NULL;
                ALTER TABLE "PackageVersions" ADD "Readme" text NULL;
                ALTER TABLE "PackageVersions" ADD "SkillsJson" jsonb NULL;
                ALTER TABLE "PackageVersions" ADD "SourceBranch" character varying(256) NULL;
                ALTER TABLE "PackageVersions" ADD "SourceCommit" character varying(64) NULL;
                ALTER TABLE "PackageVersions" ADD "SourcePath" character varying(512) NULL;
                ALTER TABLE "PackageVersions" ADD "SourceRepoUrl" character varying(512) NULL;

                CREATE FUNCTION marketplace_launch_spec(servers jsonb) RETURNS jsonb LANGUAGE sql IMMUTABLE AS $$
                    SELECT coalesce(jsonb_agg(jsonb_build_object('name', s->'name', 'transport', s->'transport', 'command', s->'command', 'args', s->'args', 'url', s->'url')
                                    ORDER BY (s->>'name') COLLATE "C"), '[]'::jsonb)
                    FROM jsonb_array_elements(CASE WHEN jsonb_typeof(servers) = 'array' THEN servers ELSE '[]'::jsonb END) s
                $$;

                WITH live AS (
                    SELECT DISTINCT ON (v."PackageId") v."PackageId", v."Id"
                    FROM "PackageVersions" v WHERE NOT v."Yanked"
                    ORDER BY v."PackageId", string_to_array(v."Version", '.')::int[] DESC
                )
                UPDATE "PackageVersions" v SET
                    "McpApproval" = CASE
                        WHEN NOT ('mcpServer' = ANY(v."ComponentKinds")) AND (v."McpServersJson" IS NULL OR jsonb_typeof(v."McpServersJson") <> 'array' OR jsonb_array_length(v."McpServersJson") = 0) THEN 'NotRequired'
                        WHEN p."McpApprovedBy" IS NOT NULL AND p."McpApprovedSpec" IS NOT NULL AND left(p."McpApprovedSpec", 7) <> 'sha256:'
                             AND p."McpApprovedSpec"::jsonb = marketplace_launch_spec(v."McpServersJson") THEN 'Approved'
                        WHEN p."McpApprovedBy" IS NOT NULL AND (p."McpApprovedSpec" IS NULL OR left(p."McpApprovedSpec", 7) = 'sha256:')
                             AND v."Id" IN (SELECT "Id" FROM live) THEN 'Approved'
                        WHEN p."McpDeclineNote" IS NOT NULL AND v."Id" IN (SELECT "Id" FROM live) THEN 'Rejected'
                        ELSE 'Pending'
                    END
                FROM "Packages" p WHERE p."Id" = v."PackageId";
                UPDATE "PackageVersions" v SET "McpReviewedBy" = p."McpApprovedBy", "McpReviewedAt" = p."McpApprovedAt"
                FROM "Packages" p WHERE p."Id" = v."PackageId" AND v."McpApproval" = 'Approved';
                UPDATE "PackageVersions" v SET "McpReviewNote" = p."McpDeclineNote"
                FROM "Packages" p WHERE p."Id" = v."PackageId" AND v."McpApproval" = 'Rejected';
                ALTER TABLE "PackageVersions" ALTER COLUMN "McpApproval" SET NOT NULL;
                CREATE INDEX "IX_PackageVersions_McpApproval" ON "PackageVersions" ("McpApproval");

                UPDATE "PackageVersions" v SET "McpServersJson" = (
                    SELECT coalesce(jsonb_agg(jsonb_build_object(
                        'name', s->'name',
                        'transport', s->'transport',
                        'url', s->'url',
                        'command', s->'command',
                        'args', coalesce(s->'args', '[]'::jsonb),
                        'auth', CASE WHEN s->>'transport' IN ('streamable-http', 'sse') THEN to_jsonb('none'::text) ELSE 'null'::jsonb END,
                        'runtime', CASE regexp_replace(lower(regexp_replace(coalesce(s->>'command', ''), '^.*[\\/]', '')), '\.(exe|cmd|bat)$', '')
                            WHEN 'uv' THEN to_jsonb('uv'::text) WHEN 'uvx' THEN to_jsonb('uv'::text)
                            WHEN 'node' THEN to_jsonb('node'::text) WHEN 'npx' THEN to_jsonb('node'::text)
                            WHEN 'docker' THEN to_jsonb('docker'::text)
                            ELSE 'null'::jsonb END,
                        'headerNames', coalesce(s->'headerNames', '[]'::jsonb),
                        'env', (SELECT coalesce(jsonb_agg(jsonb_build_object('name', e, 'required', true, 'secret', false, 'description', null, 'helpUrl', null)), '[]'::jsonb)
                                FROM jsonb_array_elements_text(coalesce(s->'envNames', '[]'::jsonb)) e),
                        'path', (SELECT to_jsonb(c->>'path') FROM jsonb_array_elements(coalesce(v."ManifestJson"->'components', '[]'::jsonb)) c WHERE c->>'kind' = 'mcpServer' LIMIT 1)
                    ) ORDER BY (s->>'name') COLLATE "C"), '[]'::jsonb)
                    FROM jsonb_array_elements(v."McpServersJson") s)
                WHERE jsonb_typeof(v."McpServersJson") = 'array';

                UPDATE "PackageVersions" v SET "SkillsJson" = (
                    SELECT coalesce(jsonb_agg(jsonb_build_object(
                        'name', coalesce(c->>'id', regexp_replace(rtrim(c->>'path', '/'), '^.*/', '')),
                        'description', null,
                        'tags', '[]'::jsonb,
                        'path', rtrim(c->>'path', '/'))), '[]'::jsonb)
                    FROM jsonb_array_elements(coalesce(v."ManifestJson"->'components', '[]'::jsonb)) c WHERE c->>'kind' = 'skill');

                DROP FUNCTION marketplace_launch_spec(jsonb);
                ALTER TABLE "Packages" DROP COLUMN "McpApprovedAt";
                ALTER TABLE "Packages" DROP COLUMN "McpApprovedBy";
                ALTER TABLE "Packages" DROP COLUMN "McpApprovedSpec";
                ALTER TABLE "Packages" DROP COLUMN "McpDeclineNote";
                ALTER TABLE "Bundles" ADD "GrantTeamItems" boolean NOT NULL DEFAULT FALSE;
                ALTER TABLE "Packages" ALTER COLUMN "ManagedByGit" DROP DEFAULT;
                ALTER TABLE "PackageVersions" ALTER COLUMN "ManagedByGit" DROP DEFAULT;
                ALTER TABLE "Bundles" ALTER COLUMN "GrantTeamItems" DROP DEFAULT;

                -- Defaults V1 migrations left behind to fill existing rows; the model sets every value, as on a new database.
                ALTER TABLE "AccessRules" ALTER COLUMN "Teams" DROP DEFAULT;
                ALTER TABLE "AccessRules" ALTER COLUMN "Visibility" DROP DEFAULT;
                ALTER TABLE "Heartbeats" ALTER COLUMN "Device" DROP DEFAULT;
                ALTER TABLE "Heartbeats" ALTER COLUMN "InstalledVersionsJson" DROP DEFAULT;
                ALTER TABLE "PackageVersions" ALTER COLUMN "Tags" DROP DEFAULT;
                ALTER TABLE "Packages" ALTER COLUMN "RevokedByAdmin" DROP DEFAULT;
                ALTER TABLE "Publishers" ALTER COLUMN "Kind" DROP DEFAULT;
                """);

            migrationBuilder.DropTable(name: "Links");
            migrationBuilder.DropTable(name: "NamespaceArchives");
            migrationBuilder.DropTable(name: "Suggestions");
            migrationBuilder.DropTable(name: "People");
            migrationBuilder.Sql("""
                DROP FUNCTION marketplace_user_id(text);
                DROP TABLE "__V2Keys";
                DROP TABLE "__V2Accounts";
                DROP FUNCTION marketplace_account_key(text);
                """);

            migrationBuilder.CreateTable(
                name: "McpUsage",
                columns: table => new
                {
                    Day = table.Column<DateOnly>(type: "date", nullable: false),
                    Server = table.Column<string>(type: "character varying(81)", maxLength: 81, nullable: false),
                    Tool = table.Column<string>(type: "character varying(128)", maxLength: 128, nullable: false),
                    App = table.Column<string>(type: "character varying(64)", maxLength: 64, nullable: false),
                    Environment = table.Column<string>(type: "character varying(32)", maxLength: 32, nullable: false),
                    Subject = table.Column<string>(type: "character varying(64)", maxLength: 64, nullable: false),
                    Calls = table.Column<int>(type: "integer", nullable: false),
                    ErrorsJson = table.Column<string>(type: "jsonb", nullable: false),
                    P50Ms = table.Column<int>(type: "integer", nullable: true),
                    P95Ms = table.Column<int>(type: "integer", nullable: true),
                    ReceivedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_McpUsage", x => new { x.Day, x.Server, x.Tool, x.App, x.Environment, x.Subject });
                });

            migrationBuilder.CreateTable(
                name: "TeamGroupBindings",
                columns: table => new
                {
                    Namespace = table.Column<string>(type: "character varying(16)", maxLength: 16, nullable: false),
                    Group = table.Column<string>(type: "character varying(256)", maxLength: 256, nullable: false),
                    Role = table.Column<string>(type: "character varying(16)", maxLength: 16, nullable: false),
                    AddedBy = table.Column<string>(type: "character varying(256)", maxLength: 256, nullable: false),
                    AddedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_TeamGroupBindings", x => new { x.Namespace, x.Group });
                    table.ForeignKey(
                        name: "FK_TeamGroupBindings_Publishers_Namespace",
                        column: x => x.Namespace,
                        principalTable: "Publishers",
                        principalColumn: "Namespace",
                        onDelete: ReferentialAction.Cascade);
                });

            migrationBuilder.CreateTable(
                name: "ApiTokens",
                columns: table => new
                {
                    Id = table.Column<int>(type: "integer", nullable: false)
                        .Annotation("Npgsql:ValueGenerationStrategy", NpgsqlValueGenerationStrategy.IdentityByDefaultColumn),
                    Name = table.Column<string>(type: "character varying(64)", maxLength: 64, nullable: false),
                    Prefix = table.Column<string>(type: "character varying(16)", maxLength: 16, nullable: false),
                    Hash = table.Column<string>(type: "character varying(64)", maxLength: 64, nullable: false),
                    Scope = table.Column<string>(type: "character varying(16)", maxLength: 16, nullable: false),
                    Namespace = table.Column<string>(type: "character varying(16)", maxLength: 16, nullable: false),
                    BundleNamespace = table.Column<string>(type: "character varying(16)", maxLength: 16, nullable: true),
                    BundleId = table.Column<string>(type: "character varying(64)", maxLength: 64, nullable: true),
                    CreatedByUserId = table.Column<int>(type: "integer", nullable: false),
                    CreatedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: false),
                    ExpiresAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: true),
                    RevokedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: true),
                    LastUsedAt = table.Column<DateTime>(type: "timestamp with time zone", nullable: true)
                },
                constraints: table =>
                {
                    table.PrimaryKey("PK_ApiTokens", x => x.Id);
                    table.ForeignKey(
                        name: "FK_ApiTokens_Bundles_BundleNamespace_BundleId",
                        columns: x => new { x.BundleNamespace, x.BundleId },
                        principalTable: "Bundles",
                        principalColumns: new[] { "Namespace", "BundleId" },
                        onDelete: ReferentialAction.Cascade);
                    table.ForeignKey(
                        name: "FK_ApiTokens_Publishers_Namespace",
                        column: x => x.Namespace,
                        principalTable: "Publishers",
                        principalColumn: "Namespace",
                        onDelete: ReferentialAction.Cascade);
                    table.ForeignKey(
                        name: "FK_ApiTokens_Users_CreatedByUserId",
                        column: x => x.CreatedByUserId,
                        principalTable: "Users",
                        principalColumn: "Id",
                        onDelete: ReferentialAction.Restrict);
                });

            migrationBuilder.CreateIndex(name: "IX_Publishers_OwnerUserId", table: "Publishers", column: "OwnerUserId");
            migrationBuilder.CreateIndex(name: "IX_Publishers_StarterKitNamespace_StarterKitBundleId", table: "Publishers", columns: new[] { "StarterKitNamespace", "StarterKitBundleId" });
            migrationBuilder.CreateIndex(name: "IX_AccessRuleUsers_UserId", table: "AccessRuleUsers", column: "UserId");
            migrationBuilder.CreateIndex(name: "IX_ApiTokens_BundleNamespace_BundleId", table: "ApiTokens", columns: new[] { "BundleNamespace", "BundleId" });
            migrationBuilder.CreateIndex(name: "IX_ApiTokens_CreatedByUserId", table: "ApiTokens", column: "CreatedByUserId");
            migrationBuilder.CreateIndex(name: "IX_ApiTokens_Hash", table: "ApiTokens", column: "Hash", unique: true);
            migrationBuilder.CreateIndex(name: "IX_ApiTokens_Namespace", table: "ApiTokens", column: "Namespace");
            migrationBuilder.CreateIndex(name: "IX_Feedback_PackageId_Status", table: "Feedback", columns: new[] { "PackageId", "Status" });
            migrationBuilder.CreateIndex(name: "IX_Feedback_SubmittedByUserId", table: "Feedback", column: "SubmittedByUserId");
            migrationBuilder.CreateIndex(name: "IX_McpUsage_Server_Day", table: "McpUsage", columns: new[] { "Server", "Day" });
            migrationBuilder.CreateIndex(name: "IX_NamespacePublishers_Subject", table: "NamespacePublishers", column: "Subject");
            migrationBuilder.CreateIndex(name: "IX_Users_Key", table: "Users", column: "Key", unique: true);
            migrationBuilder.CreateIndex(name: "IX_Users_Namespace", table: "Users", column: "Namespace", unique: true);

            migrationBuilder.AddForeignKey(name: "FK_Blocks_Users_UserId", table: "Blocks", column: "UserId", principalTable: "Users", principalColumn: "Id", onDelete: ReferentialAction.Cascade);
            migrationBuilder.AddForeignKey(name: "FK_Bundles_Publishers_Namespace", table: "Bundles", column: "Namespace", principalTable: "Publishers", principalColumn: "Namespace", onDelete: ReferentialAction.Cascade);
            migrationBuilder.AddForeignKey(name: "FK_Events_Users_UserId", table: "Events", column: "UserId", principalTable: "Users", principalColumn: "Id", onDelete: ReferentialAction.Cascade);
            migrationBuilder.AddForeignKey(name: "FK_Heartbeats_Users_UserId", table: "Heartbeats", column: "UserId", principalTable: "Users", principalColumn: "Id", onDelete: ReferentialAction.Cascade);
            migrationBuilder.AddForeignKey(name: "FK_Notifications_Users_UserId", table: "Notifications", column: "UserId", principalTable: "Users", principalColumn: "Id", onDelete: ReferentialAction.Cascade);
            migrationBuilder.AddForeignKey(name: "FK_Packages_Publishers_Namespace", table: "Packages", column: "Namespace", principalTable: "Publishers", principalColumn: "Namespace", onDelete: ReferentialAction.Restrict);
            migrationBuilder.AddForeignKey(name: "FK_Publishers_Bundles_StarterKitNamespace_StarterKitBundleId", table: "Publishers", columns: new[] { "StarterKitNamespace", "StarterKitBundleId" }, principalTable: "Bundles", principalColumns: new[] { "Namespace", "BundleId" }, onDelete: ReferentialAction.SetNull);
            migrationBuilder.AddForeignKey(name: "FK_Publishers_Users_OwnerUserId", table: "Publishers", column: "OwnerUserId", principalTable: "Users", principalColumn: "Id", onDelete: ReferentialAction.Restrict);
            migrationBuilder.AddForeignKey(name: "FK_Reports_Packages_PackageId", table: "Reports", column: "PackageId", principalTable: "Packages", principalColumn: "Id", onDelete: ReferentialAction.Cascade);
            migrationBuilder.AddForeignKey(name: "FK_Reports_Users_ReporterUserId", table: "Reports", column: "ReporterUserId", principalTable: "Users", principalColumn: "Id", onDelete: ReferentialAction.Cascade);
            migrationBuilder.AddForeignKey(name: "FK_TeamMembers_Publishers_Namespace", table: "TeamMembers", column: "Namespace", principalTable: "Publishers", principalColumn: "Namespace", onDelete: ReferentialAction.Cascade);
            migrationBuilder.AddForeignKey(name: "FK_TeamMembers_Users_UserId", table: "TeamMembers", column: "UserId", principalTable: "Users", principalColumn: "Id", onDelete: ReferentialAction.Cascade);
        }

        /// <inheritdoc />
        protected override void Down(MigrationBuilder migrationBuilder) =>
            throw new NotSupportedException("V2 merges account spellings into users and drops share links, suggestions, and namespace archives, so it can't be undone. Restore the database backup taken before the upgrade.");
    }
}
