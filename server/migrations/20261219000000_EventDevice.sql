ALTER TABLE "Events"
    ADD COLUMN IF NOT EXISTS "Device" text;

CREATE INDEX IF NOT EXISTS "IX_Events_UserId_Device_OccurredAt"
    ON "Events" ("UserId", "Device", "OccurredAt");

-- Collapse legacy :windows-vdi heartbeat rows into :windows per user, keeping
-- the newest OccurredAt row while preserving Environment = 'windows-vdi' when
-- applicable so existing pilot users immediately merge from 2 devices to 1.
CREATE TEMP TABLE "__merge_vdi_heartbeats" ON COMMIT DROP AS
WITH affected_pairs AS (
    SELECT DISTINCT
        "UserId",
        left("Device", length("Device") - 12) || ':windows' AS target_device
    FROM "Heartbeats"
    WHERE length("Device") > 12
      AND lower(right("Device", 12)) = ':windows-vdi'
),
candidates AS (
    SELECT
        h."UserId",
        ap.target_device,
        h."Device" AS source_device,
        h."OccurredAt",
        h."ClientVersion",
        h."OsBuild",
        h."Environment",
        h."Agents",
        h."Installed",
        h."ChecksJson",
        h."InstalledVersionsJson",
        h."ReceivedAt"
    FROM "Heartbeats" h
    JOIN affected_pairs ap
      ON ap."UserId" = h."UserId"
     AND (
         h."Device" = ap.target_device
         OR (
             length(h."Device") > 12
             AND lower(right(h."Device", 12)) = ':windows-vdi'
             AND left(h."Device", length(h."Device") - 12) || ':windows' = ap.target_device
         )
     )
),
has_vdi_env AS (
    SELECT
        "UserId",
        target_device,
        bool_or("Environment" = 'windows-vdi') AS any_vdi
    FROM candidates
    GROUP BY "UserId", target_device
)
SELECT DISTINCT ON (c."UserId", c.target_device)
    c."UserId",
    c.target_device,
    c."OccurredAt",
    c."ClientVersion",
    c."OsBuild",
    CASE
        WHEN c."Environment" = 'windows-vdi' THEN 'windows-vdi'
        WHEN c."Environment" IS NULL AND v.any_vdi THEN 'windows-vdi'
        ELSE c."Environment"
    END AS merged_environment,
    c."Agents",
    c."Installed",
    c."ChecksJson",
    c."InstalledVersionsJson",
    c."ReceivedAt"
FROM candidates c
JOIN has_vdi_env v
  ON v."UserId" = c."UserId"
 AND v.target_device = c.target_device
ORDER BY c."UserId", c.target_device, c."OccurredAt" DESC,
    CASE WHEN c.source_device = c.target_device THEN 0 ELSE 1 END;

DELETE FROM "Heartbeats" h
WHERE EXISTS (
    SELECT 1
    FROM "__merge_vdi_heartbeats" m
    WHERE m."UserId" = h."UserId"
      AND (
          h."Device" = m.target_device
          OR (
              length(h."Device") > 12
              AND lower(right(h."Device", 12)) = ':windows-vdi'
              AND left(h."Device", length(h."Device") - 12) || ':windows' = m.target_device
          )
      )
);

INSERT INTO "Heartbeats" (
    "UserId", "Device", "OccurredAt", "ClientVersion", "OsBuild",
    "Environment", "Agents", "Installed", "ChecksJson",
    "InstalledVersionsJson", "ReceivedAt"
)
SELECT
    "UserId", target_device, "OccurredAt", "ClientVersion", "OsBuild",
    merged_environment, "Agents", "Installed", "ChecksJson",
    "InstalledVersionsJson", "ReceivedAt"
FROM "__merge_vdi_heartbeats";

INSERT INTO "__EFMigrationsHistory" ("MigrationId", "ProductVersion")
VALUES ('20261219000000_EventDevice', '10.0.15');
