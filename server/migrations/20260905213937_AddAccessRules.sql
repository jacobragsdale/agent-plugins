CREATE TABLE "AccessRules" (
    "Target" character varying(81) NOT NULL,
    "Users" text[] NOT NULL,
    "Groups" text[] NOT NULL,
    "UpdatedBy" character varying(256) NOT NULL,
    "UpdatedAt" timestamp with time zone NOT NULL,
    CONSTRAINT "PK_AccessRules" PRIMARY KEY ("Target")
);

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20260905213937_AddAccessRules', '10.0.15');
