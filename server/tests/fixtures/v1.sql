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
