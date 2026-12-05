using System.Globalization;
using System.Text;
using System.Text.Json;
using System.Text.RegularExpressions;
using Marketplace.Api.Access;
using Marketplace.Api.Auth;
using Marketplace.Api.Data;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.Caching.Memory;

namespace Marketplace.Api.Events;

/// <summary>
/// One client event. Fields beyond <c>kind</c>, <c>occurredAt</c>, and <c>clientVersion</c> depend on the kind. An
/// <c>mcp_usage</c> event is one day's rollup for one tool: <see cref="Server"/> (<c>ns/pkg</c>), <see cref="Tool"/>,
/// <see cref="App"/>, <see cref="Environment"/>, <see cref="Calls"/>, <see cref="Errors"/> by kind, latency
/// percentiles, and <see cref="Day"/>; it needs no <c>occurredAt</c>.
/// </summary>
public sealed record ClientEventDto(
    string Kind,
    DateTimeOffset? OccurredAt,
    string? ClientVersion,
    string? OsBuild = null,
    string[]? Agents = null,
    string[]? Installed = null,
    Dictionary<string, string>? Checks = null,
    string? PackageId = null,
    string? Version = null,
    string? FromVersion = null,
    string? ToVersion = null,
    string? Device = null,
    Dictionary<string, string>? InstalledVersions = null,
    string? Environment = null,
    string? Server = null,
    string? Tool = null,
    string? App = null,
    int? Calls = null,
    Dictionary<string, int>? Errors = null,
    int? P50Ms = null,
    int? P95Ms = null,
    DateOnly? Day = null);

public sealed record EventsBatch(ClientEventDto[] Events);

public sealed record EventsAccepted(int Accepted, int Duplicates, int Rejected, string[] Problems);

public sealed record DailyCount(DateOnly Day, int Count);

public sealed record PackageStats(
    string Id,
    int Installs,
    int ActiveUsers,
    IReadOnlyList<DailyCount> InstallsByDay,
    IReadOnlyDictionary<string, int> AgentMix);

public sealed record ActiveUsers(int Day, int Week, int Month);

/// <summary>The caller's desktop app, from its latest heartbeat and the installs and uninstalls reported since.</summary>
public sealed record AppView(string Version, string Os, string? Environment, DateTime LastSeenAt, string[] Installed);

public sealed record TopPackage(string Id, int ActiveUsers);

/// <summary>One PC that last reported a package installed, for the admin's "who has it" list.</summary>
public sealed record InstallView(string Account, string Device, string? Version, string ClientVersion, string? Environment, DateTime LastSeenAt);

public sealed record AdminSummary(
    ActiveUsers ActiveUsers,
    int Publishers,
    int Packages,
    IReadOnlyDictionary<string, int> ClientVersions,
    IReadOnlyDictionary<string, int> AgentMix,
    IReadOnlyDictionary<string, int> Environments,
    IReadOnlyList<TopPackage> TopPackages,
    IReadOnlyDictionary<string, int> PreflightFailures,
    int OpenReports);

public sealed partial class EventsService(MarketplaceDbContext db, AccessService access, IMemoryCache cache, TimeProvider timeProvider)
{
    public const int MaxBatch = 500;
    public const string McpUsageKind = "mcp_usage";
    private static readonly HashSet<string> Kinds = ["heartbeat", "install", "update", "uninstall", McpUsageKind];
    private static readonly HashSet<string> Environments = ["windows-vdi", "wsl", "linux-container", "linux", "windows"];
    private static readonly TimeSpan FutureTolerance = TimeSpan.FromMinutes(10);
    private static readonly TimeSpan MaxAge = TimeSpan.FromDays(30);
    private static readonly TimeSpan CountsLifetime = TimeSpan.FromSeconds(60);
    private static readonly TimeSpan MetricsLifetime = TimeSpan.FromSeconds(30);
    private const string CountsKey = "marketplace.counts";
    private const string MetricsKey = "marketplace.metrics";

    /// <summary>An app not heard from for this long is treated as gone.</summary>
    private static readonly TimeSpan AppWindow = TimeSpan.FromDays(30);

    public async Task<EventsAccepted> RecordAsync(MarketplaceIdentity identity, EventsBatch batch, CancellationToken cancellationToken)
    {
        if (batch.Events.Length > MaxBatch)
        {
            throw new ProblemException(422, $"A batch holds at most {MaxBatch} events; this one has {batch.Events.Length}.");
        }

        var now = timeProvider.GetUtcNow();
        var received = now.UtcDateTime;
        var accepted = 0;
        var duplicates = 0;
        var problems = new List<string>();
        var heartbeats = new Dictionary<string, Heartbeat>(StringComparer.Ordinal);
        var pending = new List<ClientEvent>();
        var usage = new Dictionary<(DateOnly, string, string, string, string), McpUsage>();
        var seen = new HashSet<(string, DateTime, string?)>();
        var named = batch.Events.Select(dto => dto?.PackageId).OfType<string>().Distinct(StringComparer.Ordinal).ToArray();
        var known = (await db.Packages.Select(package => package.Namespace + "/" + package.PackageId).Where(id => named.Contains(id)).ToListAsync(cancellationToken))
            .ToHashSet(StringComparer.Ordinal);
        // An install or update counts toward the package's installs, which keep its owners from deleting it, so it
        // must name a package the caller can see. Uninstalls stay open to people who lost access since.
        var installable = batch.Events.Any(dto => dto?.Kind is "install" or "update")
            ? await access.VisibleIdsAsync(identity, cancellationToken)
            : [];

        foreach (var dto in batch.Events)
        {
            if (dto is null)
            {
                problems.Add("An event is null.");
                continue;
            }

            if (dto.Kind is null || !Kinds.Contains(dto.Kind))
            {
                problems.Add($"Unknown event kind {dto.Kind ?? "(none)"}.");
                continue;
            }

            if (dto.Kind == McpUsageKind)
            {
                if (UsageRow(identity, dto, now, received) is not { } row)
                {
                    problems.Add($"mcp_usage for {dto.Server ?? "(no server)"} needs server (ns/pkg), tool, app, calls, and a day in the last 30.");
                    continue;
                }

                usage[(row.Day, row.Server, row.Tool, row.App, row.Environment)] = row;
                accepted++;
                continue;
            }

            if (identity.UserId is not { } userId)
            {
                problems.Add($"{dto.Kind} comes from a person's app; a pipeline or token reports mcp_usage only.");
                continue;
            }

            if (dto.OccurredAt is not { } occurred || occurred > now + FutureTolerance || occurred < now - MaxAge)
            {
                problems.Add($"{dto.Kind} at {dto.OccurredAt:O} is outside the accepted window.");
                continue;
            }

            if (string.IsNullOrWhiteSpace(dto.ClientVersion) || dto.ClientVersion.Length > 64)
            {
                problems.Add($"{dto.Kind} has no client version.");
                continue;
            }

            var occurredAt = occurred.UtcDateTime;
            var agents = Clean(dto.Agents, 16, 32);
            if (dto.Kind == "heartbeat")
            {
                var installed = Clean(dto.Installed, 2000, 81);
                var candidate = new Heartbeat
                {
                    UserId = userId,
                    Device = Clip(dto.Device?.Trim(), 120) ?? string.Empty,
                    OccurredAt = occurredAt,
                    ClientVersion = dto.ClientVersion,
                    OsBuild = Clip(dto.OsBuild, 120) ?? string.Empty,
                    Environment = Environment(dto.Environment),
                    Agents = agents,
                    Installed = installed,
                    ChecksJson = JsonSerializer.Serialize(CleanChecks(dto.Checks)),
                    InstalledVersionsJson = JsonSerializer.Serialize((dto.InstalledVersions ?? [])
                        .Where(pair => installed.Contains(pair.Key) && pair.Value is { Length: > 0 and <= 64 })
                        .ToDictionary(pair => pair.Key, pair => pair.Value, StringComparer.Ordinal)),
                    ReceivedAt = received,
                };
                if (!heartbeats.TryGetValue(candidate.Device, out var latest) || candidate.OccurredAt > latest.OccurredAt)
                {
                    heartbeats[candidate.Device] = candidate;
                }

                accepted++;
                continue;
            }

            if (string.IsNullOrWhiteSpace(dto.PackageId) || dto.PackageId.Length > 81 || !dto.PackageId.Contains('/'))
            {
                problems.Add($"{dto.Kind} has no canonical package id.");
                continue;
            }

            // The same words for a package the caller can't see, so the answer doesn't tell them it exists.
            if (!known.Contains(dto.PackageId) || (dto.Kind != "uninstall" && !installable.Contains(dto.PackageId)))
            {
                problems.Add($"{dto.Kind} names {dto.PackageId}, which the marketplace has never had.");
                continue;
            }

            if (!seen.Add((dto.Kind, occurredAt, dto.PackageId)))
            {
                duplicates++;
                continue;
            }

            pending.Add(new ClientEvent
            {
                UserId = userId,
                Kind = dto.Kind,
                OccurredAt = occurredAt,
                ClientVersion = dto.ClientVersion,
                PackageId = dto.PackageId,
                Version = Clip(dto.Kind == "update" ? dto.ToVersion ?? dto.Version : dto.Version, 64),
                FromVersion = Clip(dto.FromVersion, 64),
                Agents = agents,
                ReceivedAt = received,
            });
        }

        if (pending.Count > 0)
        {
            var userId = identity.UserId!.Value;
            var kinds = pending.Select(item => item.Kind).Distinct().ToArray();
            var earliest = pending.Min(item => item.OccurredAt);
            var existing = await db.Events
                .Where(item => item.UserId == userId && kinds.Contains(item.Kind) && item.OccurredAt >= earliest)
                .Select(item => new { item.Kind, item.OccurredAt, item.PackageId })
                .ToListAsync(cancellationToken);
            var existingKeys = existing.Select(item => (item.Kind, item.OccurredAt, item.PackageId)).ToHashSet();
            foreach (var item in pending)
            {
                if (existingKeys.Contains((item.Kind, item.OccurredAt, item.PackageId)))
                {
                    duplicates++;
                    continue;
                }

                db.Events.Add(item);
                accepted++;
            }
        }

        if (identity.UserId is { } owner && heartbeats.Count > 0)
        {
            if (heartbeats.Keys.Any(device => device.Length > 0))
            {
                // A device-less row is an app from before devices were reported, most likely this same PC.
                await db.Heartbeats.Where(candidate => candidate.UserId == owner && candidate.Device == string.Empty).ExecuteDeleteAsync(cancellationToken);
                heartbeats.Remove(string.Empty);
            }

            foreach (var heartbeat in heartbeats.Values)
            {
                var current = await db.Heartbeats.FindAsync([owner, heartbeat.Device], cancellationToken);
                if (current is null)
                {
                    db.Heartbeats.Add(heartbeat);
                }
                else if (heartbeat.OccurredAt >= current.OccurredAt)
                {
                    current.OccurredAt = heartbeat.OccurredAt;
                    current.ClientVersion = heartbeat.ClientVersion;
                    current.OsBuild = heartbeat.OsBuild;
                    current.Environment = heartbeat.Environment ?? current.Environment;
                    current.Agents = heartbeat.Agents;
                    current.Installed = heartbeat.Installed;
                    current.ChecksJson = heartbeat.ChecksJson;
                    current.InstalledVersionsJson = heartbeat.InstalledVersionsJson;
                    current.ReceivedAt = heartbeat.ReceivedAt;
                }
            }
        }

        foreach (var row in usage.Values)
        {
            // A resend of the same day replaces the earlier rollup: the bridge sends running totals.
            await db.Database.ExecuteSqlAsync(
                $"""
                INSERT INTO "McpUsage" ("Day", "Server", "Tool", "App", "Environment", "Subject", "Calls", "ErrorsJson", "P50Ms", "P95Ms", "ReceivedAt")
                VALUES ({row.Day}, {row.Server}, {row.Tool}, {row.App}, {row.Environment}, {row.Subject}, {row.Calls}, CAST({row.ErrorsJson} AS jsonb), {row.P50Ms}, {row.P95Ms}, {row.ReceivedAt})
                ON CONFLICT ("Day", "Server", "Tool", "App", "Environment", "Subject") DO UPDATE SET
                    "Calls" = EXCLUDED."Calls", "ErrorsJson" = EXCLUDED."ErrorsJson", "P50Ms" = EXCLUDED."P50Ms", "P95Ms" = EXCLUDED."P95Ms", "ReceivedAt" = EXCLUDED."ReceivedAt"
                """,
                cancellationToken);
        }

        await db.SaveChangesAsync(cancellationToken);
        if (pending.Count > 0)
        {
            // Installs are rare next to heartbeats, and the person who just installed expects to be counted.
            cache.Remove(CountsKey);
        }

        return new EventsAccepted(accepted, duplicates, problems.Count, problems.ToArray());
    }

    /// <summary>An <c>mcp_usage</c> rollup as a row, or null when it is malformed. Names are clipped, never stored raw beyond their limits.</summary>
    private static McpUsage? UsageRow(MarketplaceIdentity identity, ClientEventDto dto, DateTimeOffset now, DateTime received)
    {
        var day = dto.Day ?? (dto.OccurredAt is { } occurred ? DateOnly.FromDateTime(occurred.UtcDateTime) : null);
        var today = DateOnly.FromDateTime(now.UtcDateTime);
        if (day is not { } date || date > today.AddDays(1) || date < today.AddDays(-30)
            || dto.Server is not { Length: > 2 and <= 81 } server || !server.Contains('/')
            || dto.Tool is not { Length: > 0 and <= 128 } tool
            || dto.App is not { Length: > 0 and <= 64 } app
            || dto.Calls is not { } calls || calls < 0)
        {
            return null;
        }

        var errors = (dto.Errors ?? [])
            .Where(pair => ErrorKindPattern().IsMatch(pair.Key) && pair.Value > 0)
            .Take(32)
            .ToDictionary(pair => pair.Key, pair => pair.Value, StringComparer.Ordinal);
        return new McpUsage
        {
            Day = date,
            Server = server,
            Tool = tool,
            App = app,
            Environment = Environment(dto.Environment) ?? "unknown",
            Subject = identity.Subject,
            Calls = calls,
            ErrorsJson = JsonSerializer.Serialize(errors),
            P50Ms = dto.P50Ms is >= 0 ? dto.P50Ms : null,
            P95Ms = dto.P95Ms is >= 0 ? dto.P95Ms : null,
            ReceivedAt = received,
        };
    }

    /// <summary>The caller's most recently heard-from desktop app.</summary>
    public async Task<AppView?> AppAsync(MarketplaceIdentity identity, CancellationToken cancellationToken)
    {
        if (identity.UserId is not { } userId)
        {
            return null;
        }

        var heartbeat = await db.Heartbeats.AsNoTracking().Where(candidate => candidate.UserId == userId).OrderByDescending(candidate => candidate.OccurredAt).FirstOrDefaultAsync(cancellationToken);
        if (heartbeat is null || heartbeat.OccurredAt < timeProvider.GetUtcNow().UtcDateTime - AppWindow)
        {
            return null;
        }

        var changes = await db.Events.AsNoTracking()
            .Where(item => item.UserId == userId && item.OccurredAt > heartbeat.OccurredAt && (item.Kind == "install" || item.Kind == "uninstall"))
            .OrderBy(item => item.OccurredAt)
            .Select(item => new { item.Kind, item.PackageId })
            .ToListAsync(cancellationToken);
        var installed = heartbeat.Installed.ToList();
        foreach (var change in changes)
        {
            installed.Remove(change.PackageId!);
            if (change.Kind == "install")
            {
                installed.Add(change.PackageId!);
            }
        }

        return new AppView(heartbeat.ClientVersion, heartbeat.OsBuild, heartbeat.Environment, heartbeat.OccurredAt, installed.ToArray());
    }

    /// <summary>A package's installs (distinct people), active users, installs by day, and agent mix.</summary>
    public async Task<PackageStats> PackageStatsAsync(string canonicalId, CancellationToken cancellationToken)
    {
        var now = timeProvider.GetUtcNow().UtcDateTime;
        var since = now.AddDays(-90);
        var installs = await db.Events
            .Where(item => item.Kind == "install" && item.PackageId == canonicalId)
            .Select(item => new { item.UserId, item.OccurredAt, item.Agents })
            .ToListAsync(cancellationToken);
        var activeUsers = await db.Heartbeats
            .Where(heartbeat => heartbeat.OccurredAt >= now - AppWindow && heartbeat.Installed.Contains(canonicalId))
            .Select(heartbeat => heartbeat.UserId)
            .Distinct()
            .CountAsync(cancellationToken);
        var byDay = installs
            .Where(item => item.OccurredAt >= since)
            .GroupBy(item => DateOnly.FromDateTime(item.OccurredAt))
            .Select(group => new DailyCount(group.Key, group.Select(item => item.UserId).Distinct().Count()))
            .OrderBy(day => day.Day)
            .ToArray();
        var agentMix = installs
            .Where(item => item.OccurredAt >= since)
            .SelectMany(item => item.Agents)
            .GroupBy(agent => agent, StringComparer.Ordinal)
            .ToDictionary(group => group.Key, group => group.Count(), StringComparer.Ordinal);
        return new PackageStats(canonicalId, installs.Select(item => item.UserId).Distinct().Count(), activeUsers, byDay, agentMix);
    }

    /// <summary>
    /// Every package's installs (distinct people, all time) and active users (distinct people whose PC reported it in
    /// the last 30 days), counted in SQL and kept for a minute: the catalog asks on every request.
    /// </summary>
    public async Task<IReadOnlyDictionary<string, (int Installs, int ActiveUsers)>> CountsAsync(CancellationToken cancellationToken)
    {
        if (cache.TryGetValue(CountsKey, out IReadOnlyDictionary<string, (int, int)>? cached) && cached is not null)
        {
            return cached;
        }

        var installs = await db.Events
            .Where(clientEvent => clientEvent.Kind == "install" && clientEvent.PackageId != null)
            .GroupBy(clientEvent => clientEvent.PackageId!)
            .Select(group => new { PackageId = group.Key, Count = group.Select(item => item.UserId).Distinct().Count() })
            .ToListAsync(cancellationToken);
        var since = timeProvider.GetUtcNow().UtcDateTime - AppWindow;
        var active = await db.Heartbeats
            .Where(heartbeat => heartbeat.OccurredAt >= since)
            .SelectMany(heartbeat => heartbeat.Installed, (heartbeat, id) => new { PackageId = id, heartbeat.UserId })
            .GroupBy(pair => pair.PackageId)
            .Select(group => new { PackageId = group.Key, Count = group.Select(pair => pair.UserId).Distinct().Count() })
            .ToListAsync(cancellationToken);
        var result = new Dictionary<string, (int, int)>(StringComparer.Ordinal);
        foreach (var install in installs)
        {
            result[install.PackageId] = (install.Count, 0);
        }

        foreach (var installed in active)
        {
            result[installed.PackageId] = (result.GetValueOrDefault(installed.PackageId).Item1, installed.Count);
        }

        cache.Set(CountsKey, (IReadOnlyDictionary<string, (int, int)>)result, CountsLifetime);
        return result;
    }

    /// <summary>Whether anyone ever installed the package or reported it installed.</summary>
    public async Task<bool> EverInstalledAsync(string canonicalId, CancellationToken cancellationToken)
    {
        var since = await CreatedAtAsync(canonicalId, cancellationToken);
        return await db.Events.AnyAsync(item => item.Kind == "install" && item.PackageId == canonicalId, cancellationToken)
            || await db.Heartbeats.AnyAsync(heartbeat => heartbeat.Installed.Contains(canonicalId) && heartbeat.ReceivedAt >= since, cancellationToken);
    }

    /// <summary>
    /// When the package now under <paramref name="canonicalId"/> was created. A heartbeat received before then
    /// lists the package an admin deleted under the same id, not this one.
    /// </summary>
    private async Task<DateTime> CreatedAtAsync(string canonicalId, CancellationToken cancellationToken)
    {
        var (ns, packageId) = AccessService.Split(canonicalId);
        return await db.Packages.Where(package => package.Namespace == ns && package.PackageId == packageId)
            .Select(package => (DateTime?)package.CreatedAt)
            .SingleOrDefaultAsync(cancellationToken) ?? DateTime.MinValue;
    }

    /// <summary>Every PC whose latest heartbeat lists the package, most recent first.</summary>
    public async Task<InstallView[]> InstallsAsync(string canonicalId, CancellationToken cancellationToken)
    {
        var since = await CreatedAtAsync(canonicalId, cancellationToken);
        var heartbeats = await db.Heartbeats.AsNoTracking()
            .Where(heartbeat => heartbeat.Installed.Contains(canonicalId) && heartbeat.ReceivedAt >= since)
            .OrderByDescending(heartbeat => heartbeat.OccurredAt)
            .Join(db.Users, heartbeat => heartbeat.UserId, user => user.Id, (heartbeat, user) => new { heartbeat, user.Account })
            .ToListAsync(cancellationToken);
        return heartbeats.Select(row => new InstallView(
                row.Account,
                row.heartbeat.Device,
                JsonSerializer.Deserialize<Dictionary<string, string>>(row.heartbeat.InstalledVersionsJson)?.GetValueOrDefault(canonicalId),
                row.heartbeat.ClientVersion,
                row.heartbeat.Environment,
                row.heartbeat.OccurredAt))
            .ToArray();
    }

    public async Task<AdminSummary> AdminSummaryAsync(CancellationToken cancellationToken)
    {
        var now = timeProvider.GetUtcNow().UtcDateTime;
        var heartbeats = await db.Heartbeats.AsNoTracking().ToListAsync(cancellationToken);
        var eventUsers = await db.Events
            .Where(item => item.OccurredAt >= now.AddDays(-30))
            .Select(item => new { item.UserId, item.OccurredAt })
            .ToListAsync(cancellationToken);
        int Active(int days)
        {
            var since = now.AddDays(-days);
            return heartbeats.Where(heartbeat => heartbeat.OccurredAt >= since).Select(heartbeat => heartbeat.UserId)
                .Concat(eventUsers.Where(item => item.OccurredAt >= since).Select(item => item.UserId))
                .Distinct()
                .Count();
        }

        var recent = heartbeats.Where(heartbeat => heartbeat.OccurredAt >= now - AppWindow).ToArray();
        var preflight = new Dictionary<string, int>(StringComparer.Ordinal);
        foreach (var heartbeat in heartbeats.Where(heartbeat => heartbeat.OccurredAt >= now.AddDays(-7)))
        {
            Dictionary<string, string>? checks;
            try
            {
                checks = JsonSerializer.Deserialize<Dictionary<string, string>>(heartbeat.ChecksJson);
            }
            catch (JsonException)
            {
                continue;
            }

            foreach (var (id, status) in checks ?? [])
            {
                if (status == "fail")
                {
                    preflight[id] = preflight.GetValueOrDefault(id) + 1;
                }
            }
        }

        var top = recent
            .SelectMany(heartbeat => heartbeat.Installed.Distinct(StringComparer.Ordinal).Select(id => (id, heartbeat.UserId)))
            .Distinct()
            .GroupBy(pair => pair.id, StringComparer.Ordinal)
            .Select(group => new TopPackage(group.Key, group.Count()))
            .OrderByDescending(entry => entry.ActiveUsers)
            .ThenBy(entry => entry.Id, StringComparer.Ordinal)
            .Take(20)
            .ToArray();
        return new AdminSummary(
            new ActiveUsers(Active(1), Active(7), Active(30)),
            await db.Publishers.CountAsync(cancellationToken),
            await db.Packages.CountAsync(package => package.RevokedAt == null && package.Versions.Any(version => !version.Yanked), cancellationToken),
            recent.GroupBy(heartbeat => heartbeat.ClientVersion, StringComparer.Ordinal).ToDictionary(group => group.Key, group => group.Count(), StringComparer.Ordinal),
            recent.SelectMany(heartbeat => heartbeat.Agents.Distinct(StringComparer.Ordinal)).GroupBy(agent => agent, StringComparer.Ordinal).ToDictionary(group => group.Key, group => group.Count(), StringComparer.Ordinal),
            recent.GroupBy(heartbeat => heartbeat.Environment ?? "unknown", StringComparer.Ordinal).ToDictionary(group => group.Key, group => group.Select(heartbeat => heartbeat.UserId).Distinct().Count(), StringComparer.Ordinal),
            top,
            preflight,
            await db.Reports.CountAsync(report => report.ResolvedAt == null, cancellationToken));
    }

    /// <summary>
    /// The Prometheus text exposition for <c>/metrics</c>, rebuilt at most every 30 seconds. Counters are all-time
    /// sums of the daily rollups; latency is the calls-weighted mean of the last 7 days' daily percentiles.
    /// </summary>
    public async Task<string> MetricsAsync(CancellationToken cancellationToken)
    {
        if (cache.TryGetValue(MetricsKey, out string? cached) && cached is not null)
        {
            return cached;
        }

        var now = timeProvider.GetUtcNow().UtcDateTime;
        var calls = await db.McpUsage.AsNoTracking()
            .GroupBy(usage => new { usage.Server, usage.Tool, usage.App, usage.Environment })
            .Select(group => new { group.Key.Server, group.Key.Tool, group.Key.App, group.Key.Environment, Calls = group.Sum(usage => (long)usage.Calls) })
            .OrderBy(row => row.Server).ThenBy(row => row.Tool).ThenBy(row => row.App).ThenBy(row => row.Environment)
            .ToListAsync(cancellationToken);
        var errors = await db.Database.SqlQuery<ErrorRow>(
                $"""
                SELECT u."Server" AS "Server", e.key AS "Error", SUM(e.value::bigint) AS "Count"
                FROM "McpUsage" u CROSS JOIN LATERAL jsonb_each_text(u."ErrorsJson") e
                GROUP BY u."Server", e.key
                ORDER BY u."Server", e.key
                """)
            .ToListAsync(cancellationToken);
        var week = DateOnly.FromDateTime(now.AddDays(-7));
        var latency = await db.McpUsage.AsNoTracking()
            .Where(usage => usage.Day >= week && usage.Calls > 0)
            .GroupBy(usage => usage.Server)
            .Select(group => new
            {
                Server = group.Key,
                P50 = group.Where(usage => usage.P50Ms != null).Sum(usage => (double)usage.P50Ms! * usage.Calls) / Math.Max(1, group.Where(usage => usage.P50Ms != null).Sum(usage => (double)usage.Calls)),
                P95 = group.Where(usage => usage.P95Ms != null).Sum(usage => (double)usage.P95Ms! * usage.Calls) / Math.Max(1, group.Where(usage => usage.P95Ms != null).Sum(usage => (double)usage.Calls)),
            })
            .OrderBy(row => row.Server)
            .ToListAsync(cancellationToken);
        var installs = (await db.Events.AsNoTracking()
                .Where(item => item.Kind == "install" && item.PackageId != null)
                .Select(item => new { item.PackageId, item.Agents })
                .ToListAsync(cancellationToken))
            .SelectMany(item => item.Agents.Length == 0 ? ["unknown"] : item.Agents, (item, app) => (Package: item.PackageId!, App: app))
            .GroupBy(pair => pair)
            .Select(group => (group.Key.Package, group.Key.App, Count: group.Count()))
            .OrderBy(row => row.Package, StringComparer.Ordinal).ThenBy(row => row.App, StringComparer.Ordinal)
            .ToList();
        var since = now - AppWindow;
        var day = DateOnly.FromDateTime(since);
        var people = await db.Heartbeats.AsNoTracking().Where(heartbeat => heartbeat.OccurredAt >= since)
            .Select(heartbeat => new { Subject = "user:" + heartbeat.UserId, Environment = heartbeat.Environment ?? "unknown" })
            .ToListAsync(cancellationToken);
        var callers = await db.McpUsage.AsNoTracking().Where(usage => usage.Day >= day)
            .Select(usage => new { usage.Subject, usage.Environment })
            .Distinct()
            .ToListAsync(cancellationToken);
        var active = people.Select(row => (row.Subject, row.Environment)).Concat(callers.Select(row => (row.Subject, row.Environment)))
            .Distinct()
            .GroupBy(row => row.Environment, StringComparer.Ordinal)
            .OrderBy(group => group.Key, StringComparer.Ordinal);

        var text = new StringBuilder();
        text.Append("# HELP agent_plugins_mcp_calls_total MCP tool calls reported by mcp-bridge.\n# TYPE agent_plugins_mcp_calls_total counter\n");
        foreach (var row in calls)
        {
            Line(text, "agent_plugins_mcp_calls_total", [("server", row.Server), ("tool", row.Tool), ("app", row.App), ("environment", row.Environment)], row.Calls);
        }

        text.Append("# HELP agent_plugins_mcp_errors_total MCP tool call errors by kind.\n# TYPE agent_plugins_mcp_errors_total counter\n");
        foreach (var row in errors)
        {
            Line(text, "agent_plugins_mcp_errors_total", [("server", row.Server), ("error", row.Error)], row.Count);
        }

        text.Append("# HELP agent_plugins_mcp_latency_ms MCP tool call latency over the last 7 days.\n# TYPE agent_plugins_mcp_latency_ms gauge\n");
        foreach (var row in latency)
        {
            Line(text, "agent_plugins_mcp_latency_ms", [("server", row.Server), ("quantile", "0.5")], row.P50);
            Line(text, "agent_plugins_mcp_latency_ms", [("server", row.Server), ("quantile", "0.95")], row.P95);
        }

        text.Append("# HELP agent_plugins_installs_total Package installs by app.\n# TYPE agent_plugins_installs_total counter\n");
        foreach (var row in installs)
        {
            Line(text, "agent_plugins_installs_total", [("package", row.Package), ("app", row.App)], row.Count);
        }

        text.Append("# HELP agent_plugins_active_users People and tokens heard from in the last 30 days.\n# TYPE agent_plugins_active_users gauge\n");
        foreach (var group in active)
        {
            Line(text, "agent_plugins_active_users", [("environment", group.Key)], group.Count());
        }

        var result = text.ToString();
        cache.Set(MetricsKey, result, MetricsLifetime);
        return result;
    }

    private static void Line(StringBuilder text, string name, (string Name, string Value)[] labels, double value)
    {
        text.Append(name).Append('{');
        for (var index = 0; index < labels.Length; index++)
        {
            if (index > 0)
            {
                text.Append(',');
            }

            text.Append(labels[index].Name).Append("=\"").Append(labels[index].Value.Replace("\\", "\\\\").Replace("\"", "\\\"").Replace("\n", "\\n")).Append('"');
        }

        text.Append("} ").Append(value.ToString("0.###", CultureInfo.InvariantCulture)).Append('\n');
    }

    private sealed record ErrorRow(string Server, string Error, long Count);

    private static string? Environment(string? environment) =>
        environment?.Trim().ToLowerInvariant() is { } value && Environments.Contains(value) ? value : null;

    private static string[] Clean(string[]? values, int maxCount, int maxLength) =>
        (values ?? [])
            .Select(value => value?.Trim() ?? string.Empty)
            .Where(value => value.Length is > 0 and var length && length <= maxLength)
            .Distinct(StringComparer.Ordinal)
            .Take(maxCount)
            .ToArray();

    private static Dictionary<string, string> CleanChecks(Dictionary<string, string>? checks) =>
        (checks ?? [])
            .Where(pair => pair.Key.Length is > 0 and <= 64 && pair.Value is "ok" or "warn" or "fail" or "skipped")
            .Take(200)
            .ToDictionary(pair => pair.Key, pair => pair.Value, StringComparer.Ordinal);

    private static string? Clip(string? value, int max) =>
        value is null ? null : value.Length <= max ? value : value[..max];

    [GeneratedRegex("^[a-z0-9_]{1,32}$")]
    private static partial Regex ErrorKindPattern();
}
