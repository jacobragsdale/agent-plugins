WITH recent AS (
    SELECT * FROM "Heartbeats" WHERE "OccurredAt" >= now() - interval '30 days'
), active AS (
    SELECT "UserId", "OccurredAt" FROM recent
    UNION ALL SELECT "UserId", "OccurredAt" FROM "Events" WHERE "OccurredAt" >= now() - interval '30 days'
), versions AS (
    SELECT "ClientVersion" AS key, count(*) AS n FROM recent GROUP BY 1
), agents AS (
    SELECT key, count(*) AS n FROM recent, unnest("Agents") AS key GROUP BY 1
), environments AS (
    SELECT coalesce("Environment", 'unknown') AS key, count(DISTINCT "UserId") AS n FROM recent GROUP BY 1
), failures AS (
    SELECT key, count(*) AS n FROM recent, jsonb_each_text("ChecksJson")
    WHERE "OccurredAt" >= now() - interval '7 days' AND value='fail' GROUP BY 1
), top AS (
    SELECT id, count(DISTINCT "UserId") AS n FROM recent, unnest("Installed") AS id
    GROUP BY 1 ORDER BY 2 DESC, 1 LIMIT 20
)
SELECT jsonb_build_object(
    'activeUsers', jsonb_build_object(
        'day', count(DISTINCT "UserId") FILTER (WHERE "OccurredAt" >= now() - interval '1 day'),
        'week', count(DISTINCT "UserId") FILTER (WHERE "OccurredAt" >= now() - interval '7 days'),
        'month', count(DISTINCT "UserId")),
    'publishers', (SELECT count(*) FROM "Publishers"),
    'packages', (SELECT count(*) FROM "Packages" p WHERE p."RevokedAt" IS NULL
        AND EXISTS (SELECT FROM "PackageVersions" v WHERE v."PackageId"=p."Id" AND NOT v."Yanked")),
    'openReports', (SELECT count(*) FROM "Reports" WHERE "ResolvedAt" IS NULL),
    'clientVersions', coalesce((SELECT jsonb_object_agg(key,n) FROM versions),'{}'),
    'agentMix', coalesce((SELECT jsonb_object_agg(key,n) FROM agents),'{}'),
    'environments', coalesce((SELECT jsonb_object_agg(key,n) FROM environments),'{}'),
    'preflightFailures', coalesce((SELECT jsonb_object_agg(key,n) FROM failures),'{}'),
    'topPackages', coalesce((SELECT jsonb_agg(jsonb_build_object('id',id,'activeUsers',n) ORDER BY n DESC,id) FROM top),'[]')
) FROM active
