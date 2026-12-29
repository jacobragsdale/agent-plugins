-- The sample systems that the publishing workflow migration added describe nobody's real systems. Ones that an
-- administrator has edited stay, because editing records who did it.
DELETE FROM "TaxonomySystems" WHERE "UpdatedBy" = 'system';

-- Nothing ever checked these groups.
ALTER TABLE "TaxonomySystems" DROP COLUMN "ApprovedGroups";

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20261229000000_TaxonomyCleanup', '10.0.15');
