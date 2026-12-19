ALTER TABLE "Users"
    ADD COLUMN IF NOT EXISTS "Department" text,
    ADD COLUMN IF NOT EXISTS "Title" text;

ALTER TABLE "Packages"
    ADD COLUMN IF NOT EXISTS "OfficialOverride" boolean NOT NULL DEFAULT false;

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20261218120000_RelevanceAndAdmin', '10.0.15');
