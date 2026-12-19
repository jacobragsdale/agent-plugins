ALTER TABLE "Heartbeats" ADD COLUMN "SetupJson" jsonb;

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20261221000000_DeviceSetup', '10.0.15');
