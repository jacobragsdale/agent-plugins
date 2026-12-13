CREATE TABLE "DiscoveryProfiles" (
    "UserId" integer NOT NULL,
    "Automatic" boolean NOT NULL,
    "OfficialOnly" boolean NOT NULL,
    "Exclusions" text[] NOT NULL,
    "Revision" uuid NOT NULL,
    CONSTRAINT "PK_DiscoveryProfiles" PRIMARY KEY ("UserId"),
    CONSTRAINT "FK_DiscoveryProfiles_Users_UserId" FOREIGN KEY ("UserId") REFERENCES "Users" ("Id") ON DELETE CASCADE
);

CREATE TABLE "DiscoveryReviews" (
    "Id" uuid NOT NULL,
    "UserId" integer NOT NULL,
    "Action" text NOT NULL,
    "Payload" text NOT NULL,
    "Summary" text NOT NULL,
    "ExpiresAt" timestamp with time zone NOT NULL,
    CONSTRAINT "PK_DiscoveryReviews" PRIMARY KEY ("Id"),
    CONSTRAINT "FK_DiscoveryReviews_Users_UserId" FOREIGN KEY ("UserId") REFERENCES "Users" ("Id") ON DELETE CASCADE
);

CREATE TABLE "Endorsements" (
    "Team" character varying(16) NOT NULL,
    "PackageId" integer NOT NULL,
    "Component" text NOT NULL,
    "Fingerprint" text NOT NULL,
    "ReviewedVersion" text NOT NULL,
    CONSTRAINT "PK_Endorsements" PRIMARY KEY ("Team", "PackageId", "Component"),
    CONSTRAINT "FK_Endorsements_Packages_PackageId" FOREIGN KEY ("PackageId") REFERENCES "Packages" ("Id") ON DELETE CASCADE,
    CONSTRAINT "FK_Endorsements_Publishers_Team" FOREIGN KEY ("Team") REFERENCES "Publishers" ("Namespace") ON DELETE CASCADE
);

CREATE INDEX "IX_DiscoveryReviews_ExpiresAt" ON "DiscoveryReviews" ("ExpiresAt");

CREATE INDEX "IX_DiscoveryReviews_UserId" ON "DiscoveryReviews" ("UserId");

CREATE INDEX "IX_Endorsements_PackageId" ON "Endorsements" ("PackageId");

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20261212030836_AgentDiscovery', '10.0.15');
