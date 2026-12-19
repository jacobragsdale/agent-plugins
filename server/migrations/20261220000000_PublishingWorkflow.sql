-- Publishing workflow: independent admin team verification, curated system taxonomy,
-- Git source bindings, bound publish plans, two-digest listing revisions, and review records.

ALTER TABLE "Publishers"
    ADD COLUMN IF NOT EXISTS "AdminVerifiedAt" timestamp with time zone,
    ADD COLUMN IF NOT EXISTS "AdminVerifiedBy" text,
    ADD COLUMN IF NOT EXISTS "AdminVerificationNote" text,
    ADD COLUMN IF NOT EXISTS "AdminVerificationExpiresAt" timestamp with time zone;

CREATE TABLE IF NOT EXISTS "RepoBindings" (
    "Id" serial NOT NULL,
    "Namespace" character varying(16) NOT NULL,
    "RepoUrl" text NOT NULL,
    "ProtectedRef" text NOT NULL,
    "SourceRoot" text NOT NULL DEFAULT '.',
    "PipelineSubject" text,
    "DefaultVisibility" text NOT NULL DEFAULT 'Private',
    "CreatedBy" text NOT NULL,
    "CreatedAt" timestamp with time zone NOT NULL DEFAULT now(),
    "RevokedAt" timestamp with time zone,
    CONSTRAINT "PK_RepoBindings" PRIMARY KEY ("Id"),
    CONSTRAINT "FK_RepoBindings_Publishers_Namespace"
        FOREIGN KEY ("Namespace") REFERENCES "Publishers" ("Namespace") ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS "IX_RepoBindings_Namespace"
    ON "RepoBindings" ("Namespace");

CREATE UNIQUE INDEX IF NOT EXISTS "UX_RepoBindings_ActiveRepoRoot"
    ON "RepoBindings" (lower("RepoUrl"), lower("ProtectedRef"), lower("SourceRoot"))
    WHERE "RevokedAt" IS NULL;

ALTER TABLE "ApiTokens"
    ADD COLUMN IF NOT EXISTS "RepoBindingId" integer
        REFERENCES "RepoBindings" ("Id") ON DELETE SET NULL;

ALTER TABLE "Packages"
    ADD COLUMN IF NOT EXISTS "SourceBindingId" integer
        REFERENCES "RepoBindings" ("Id") ON DELETE SET NULL,
    ADD COLUMN IF NOT EXISTS "DetachedAt" timestamp with time zone,
    ADD COLUMN IF NOT EXISTS "DetachedFromRepoUrl" text,
    ADD COLUMN IF NOT EXISTS "ListingRevision" integer NOT NULL DEFAULT 1,
    ADD COLUMN IF NOT EXISTS "ListingDigest" text,
    ADD COLUMN IF NOT EXISTS "ListingJson" jsonb,
    ADD COLUMN IF NOT EXISTS "ContentDigest" text;

ALTER TABLE "PackageVersions"
    ADD COLUMN IF NOT EXISTS "ContentDigest" text,
    ADD COLUMN IF NOT EXISTS "ListingDigest" text,
    ADD COLUMN IF NOT EXISTS "ListingJson" jsonb,
    ADD COLUMN IF NOT EXISTS "ListingRevision" integer NOT NULL DEFAULT 1,
    ADD COLUMN IF NOT EXISTS "SourceRoot" text,
    ADD COLUMN IF NOT EXISTS "RunUrl" text,
    ADD COLUMN IF NOT EXISTS "ProvenanceMode" text NOT NULL DEFAULT 'claimed';

CREATE TABLE IF NOT EXISTS "PublishPlans" (
    "PlanId" uuid NOT NULL,
    "Kind" text NOT NULL,
    "Actor" text NOT NULL,
    "Namespace" character varying(16) NOT NULL,
    "PackageId" text,
    "BindingId" integer REFERENCES "RepoBindings" ("Id") ON DELETE SET NULL,
    "TargetVisibility" text,
    "ArchiveDigest" text NOT NULL,
    "ContentDigest" text,
    "ListingDigest" text,
    "LiveRevisionsJson" jsonb NOT NULL DEFAULT '{}'::jsonb,
    "PolicyDigest" text NOT NULL,
    "RemovalList" text[] NOT NULL DEFAULT ARRAY[]::text[],
    "SourceRepoUrl" text,
    "SourceBranch" text,
    "SourceCommit" text,
    "SourceRoot" text,
    "PreviewJson" jsonb NOT NULL,
    "ResultJson" jsonb,
    "Status" text NOT NULL DEFAULT 'pending',
    "CreatedAt" timestamp with time zone NOT NULL DEFAULT now(),
    "ExpiresAt" timestamp with time zone NOT NULL,
    "AppliedAt" timestamp with time zone,
    CONSTRAINT "PK_PublishPlans" PRIMARY KEY ("PlanId")
);

CREATE INDEX IF NOT EXISTS "IX_PublishPlans_Namespace_Status"
    ON "PublishPlans" ("Namespace", "Status");

CREATE INDEX IF NOT EXISTS "IX_PublishPlans_ExpiresAt"
    ON "PublishPlans" ("ExpiresAt");

CREATE TABLE IF NOT EXISTS "TaxonomyMeta" (
    "Id" integer NOT NULL,
    "Revision" integer NOT NULL DEFAULT 1,
    "Categories" text[] NOT NULL DEFAULT ARRAY[
        'operations', 'engineering', 'data', 'finance', 'security', 'support', 'productivity'
    ]::text[],
    "Capabilities" text[] NOT NULL DEFAULT ARRAY[
        'diagnose-job-failure', 'locate-owner', 'review-sql-migration',
        'query-warehouse', 'search-tickets', 'audit-pricing', 'summarize-notes'
    ]::text[],
    "Roles" text[] NOT NULL DEFAULT ARRAY[
        'on-call-engineer', 'support-analyst', 'data-engineer',
        'software-engineer', 'research-analyst', 'operations-analyst'
    ]::text[],
    "UpdatedAt" timestamp with time zone NOT NULL DEFAULT now(),
    CONSTRAINT "PK_TaxonomyMeta" PRIMARY KEY ("Id")
);

INSERT INTO "TaxonomyMeta" ("Id", "Revision")
VALUES (1, 1)
ON CONFLICT ("Id") DO NOTHING;

CREATE TABLE IF NOT EXISTS "TaxonomySystems" (
    "Id" text NOT NULL,
    "DisplayName" text NOT NULL,
    "Aliases" text[] NOT NULL DEFAULT ARRAY[]::text[],
    "OwningTeam" text,
    "ApprovedGroups" text[] NOT NULL DEFAULT ARRAY[]::text[],
    "UpdatedBy" text NOT NULL DEFAULT 'system',
    "UpdatedAt" timestamp with time zone NOT NULL DEFAULT now(),
    CONSTRAINT "PK_TaxonomySystems" PRIMARY KEY ("Id")
);

INSERT INTO "TaxonomySystems" ("Id", "DisplayName", "Aliases", "OwningTeam", "UpdatedBy")
VALUES
    ('batch-processing', 'Overnight Batch Processing', ARRAY['nightly batch', 'overnight jobs', 'etl']::text[], 'data-team', 'system'),
    ('data-warehouse', 'Enterprise Data Warehouse', ARRAY['warehouse', 'sql warehouse', 'analytics db']::text[], 'data-team', 'system'),
    ('issue-tracker', 'Issue & Sprint Tracker', ARRAY['jira', 'tickets', 'sprints']::text[], 'official', 'system'),
    ('source-control', 'Git & Code Review', ARRAY['git', 'pull requests', 'azure repos']::text[], 'official', 'system')
ON CONFLICT ("Id") DO NOTHING;

CREATE TABLE IF NOT EXISTS "ApprovalRecords" (
    "Id" serial NOT NULL,
    "PackageId" integer NOT NULL,
    "Version" text NOT NULL,
    "ListingRevision" integer NOT NULL DEFAULT 1,
    "Scope" text NOT NULL,
    "Decision" text NOT NULL,
    "Reviewer" text NOT NULL,
    "Evidence" text,
    "CreatedAt" timestamp with time zone NOT NULL DEFAULT now(),
    "ExpiresAt" timestamp with time zone,
    CONSTRAINT "PK_ApprovalRecords" PRIMARY KEY ("Id"),
    CONSTRAINT "FK_ApprovalRecords_Packages_PackageId"
        FOREIGN KEY ("PackageId") REFERENCES "Packages" ("Id") ON DELETE CASCADE
);

CREATE INDEX IF NOT EXISTS "IX_ApprovalRecords_PackageId"
    ON "ApprovalRecords" ("PackageId", "CreatedAt" DESC);

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20261220000000_PublishingWorkflow', '10.0.15');
