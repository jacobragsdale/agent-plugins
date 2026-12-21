-- Agents call MCP servers themselves, so nothing counts tool calls any more.
DROP TABLE "McpUsage";

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20261222000000_DropMcpUsage', '10.0.15');
