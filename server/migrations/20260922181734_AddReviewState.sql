ALTER TABLE "Reports" ADD "ResolvedAt" timestamp with time zone;

ALTER TABLE "Reports" ADD "ResolvedBy" character varying(256);

ALTER TABLE "PackageVersions" ADD "ReviewNote" character varying(2048);

ALTER TABLE "PackageVersions" ADD "ReviewState" character varying(16) NOT NULL DEFAULT 'Approved';

ALTER TABLE "PackageVersions" ADD "ReviewedAt" timestamp with time zone;

ALTER TABLE "PackageVersions" ADD "ReviewedBy" character varying(256);

ALTER TABLE "PackageVersions" ADD "Tags" text[] NOT NULL DEFAULT ARRAY[]::text[];

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260922181734_AddReviewState', '10.0.15');
