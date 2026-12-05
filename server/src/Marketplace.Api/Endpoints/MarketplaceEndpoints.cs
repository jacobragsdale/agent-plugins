using System.DirectoryServices.Protocols;
using System.Net;
using System.Reflection;
using System.Text;
using Marketplace.Api.Access;
using Marketplace.Api.Auth;
using Marketplace.Api.Catalog;
using Marketplace.Api.Configuration;
using Marketplace.Api.Data;
using Marketplace.Api.Events;
using Marketplace.Api.Notifications;
using Marketplace.Api.Packages;
using Marketplace.Api.Storage;
using Marketplace.Api.Teams;
using Microsoft.AspNetCore.Http.HttpResults;
using Microsoft.AspNetCore.Mvc;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.Options;
using Microsoft.Net.Http.Headers;

namespace Marketplace.Api.Endpoints;

/// <summary>
/// The HTTP surface, under <c>/api/v2</c>. Handlers return only their success result; every failure is a thrown
/// <see cref="ProblemException"/> that <see cref="ProblemExceptionHandler"/> writes as a problem document.
/// </summary>
public static class MarketplaceEndpoints
{
    public const string AdminPolicy = "Admin";
    public const string Prefix = "/api/v2";
    public const int MaxFileView = 1024 * 1024;
    public const int MaxReportReason = 2048;
    public const long MaxUploadRequestBytes = ArchiveInspector.MaxArchiveBytes + 1024 * 1024;

    /// <summary>Stored archives never change, so a client or proxy may keep one for a year.</summary>
    public const string ImmutableCache = "private, max-age=31536000, immutable";

    /// <summary>The only writes a pipeline or a scoped token may make.</summary>
    private static readonly HashSet<string> MachineWrites = ["Publish", "PublishRepository", "Events"];

    public static IEndpointRouteBuilder MapMarketplace(this IEndpointRouteBuilder app, IReadOnlyList<string> authSchemes)
    {
        var serverVersion = typeof(MarketplaceEndpoints).Assembly.GetCustomAttribute<AssemblyInformationalVersionAttribute>()?.InformationalVersion.Split('+')[0]
            ?? typeof(MarketplaceEndpoints).Assembly.GetName().Version?.ToString(3)
            ?? "0.0.0";

        app.MapGet("/api/health", async Task<Ok<HealthView>> (IOptions<ClientOptions> client, IOptions<AuthOptions> auth, IHostEnvironment environment, MarketplaceDbContext db, IArtifactStore store, ILoggerFactory loggers, TimeProvider time, CancellationToken cancellationToken) =>
        {
            if (!await db.Database.CanConnectAsync(cancellationToken))
            {
                throw ProblemException.DatabaseUnavailable();
            }

            // The store and LDAP are probed at most once a minute, so a monitoring loop can't hammer them.
            var now = time.GetUtcNow().UtcDateTime;
            if (_probe is not { } probe || now - probe.At > TimeSpan.FromMinutes(1))
            {
                probe = _probe = new HealthProbe(now, await store.CheckAsync(cancellationToken) ? "ok" : "error", LdapStatus(auth.Value, loggers.CreateLogger("Marketplace.Api.Health")));
            }

            return TypedResults.Ok(new HealthView(serverVersion, client.Value.MinimumVersion, client.Value.LatestVersion, environment.EnvironmentName, authSchemes, auth.Value.LdapDomain is { Length: > 0 }, probe.ArtifactStore, probe.Ldap));
        }).AllowAnonymous().WithName("Health").ProducesProblem(503);

        // Prometheus scrapes without Kerberos; Metrics:BearerToken, when set, keeps the counts private.
        app.MapGet("/metrics", async (HttpContext context, EventsService events, IOptions<MetricsOptions> metrics, CancellationToken cancellationToken) =>
        {
            if (metrics.Value.BearerToken is { Length: > 0 } expected)
            {
                var given = context.Request.Headers.Authorization.ToString();
                if (!System.Security.Cryptography.CryptographicOperations.FixedTimeEquals(Encoding.UTF8.GetBytes(given), Encoding.UTF8.GetBytes("Bearer " + expected)))
                {
                    return Results.StatusCode(StatusCodes.Status401Unauthorized);
                }
            }

            return Results.Text(await events.MetricsAsync(cancellationToken), "text/plain; version=0.0.4; charset=utf-8");
        }).AllowAnonymous().WithName("Metrics").Produces(200, contentType: "text/plain");

        // Every authenticated route settles the caller (a person, a pipeline, or a token) before it runs.
        // Credentials are ambient (Negotiate), so a browser's cross-site write is refused; the CLI and desktop send no Sec-Fetch-Site.
        var authenticated = app.MapGroup(Prefix).RequireAuthorization().AddEndpointFilter(async (invocation, next) =>
        {
            var context = invocation.HttpContext;
            var request = context.Request;
            var reading = HttpMethods.IsGet(request.Method) || HttpMethods.IsHead(request.Method);
            if (!reading && request.Headers.TryGetValue("Sec-Fetch-Site", out var site) && site.ToString() is not ("same-origin" or "none"))
            {
                throw new ProblemException(403, "The marketplace refuses changes sent from another website. Use the marketplace portal, the desktop app, or the CLI.");
            }

            var name = context.GetEndpoint()?.Metadata.GetMetadata<IEndpointNameMetadata>()?.EndpointName;
            var reporting = name is "Me" or "Events";
            if (!reporting && TooOld(request, context.RequestServices) is { } tooOld)
            {
                throw tooOld;
            }

            await context.ResolveMarketplaceIdentityAsync();
            var identity = context.MarketplaceIdentity();
            if (identity.IsBlocked && !reading && !reporting && name != "ReadNotifications")
            {
                throw new ProblemException(403, "Your account is blocked from changing anything in the marketplace. Contact the marketplace admins.");
            }

            if (identity.IsMachine && !reading && (name is null || !MachineWrites.Contains(name)))
            {
                throw new ProblemException(403, "A pipeline or token can only publish and report usage. Anything else takes a person signed in.");
            }

            return await next(invocation);
        });

        authenticated.MapGet("/me", async (HttpContext context, MarketplaceDbContext db, EventsService events, NotificationService notifications, CancellationToken cancellationToken) =>
        {
            var identity = context.MarketplaceIdentity();
            var namespaces = identity.Namespaces.ToArray();
            var open = await db.Reports.AsNoTracking().CountAsync(report => report.ResolvedAt == null && namespaces.Contains(report.Package.Namespace), cancellationToken);
            var openFeedback = await db.Feedback.AsNoTracking().CountAsync(item => item.Status == FeedbackStatus.Open && namespaces.Contains(item.Package.Namespace), cancellationToken);
            return TypedResults.Ok(new MeView(
                identity.Account,
                identity.Namespace,
                identity.DisplayName,
                identity.Namespaces,
                identity.IsAdmin,
                identity.Groups,
                identity.Teams,
                await events.AppAsync(identity, cancellationToken),
                open,
                openFeedback,
                await notifications.UnreadAsync(identity, cancellationToken),
                identity.Token));
        }).WithName("Me");

        // HEAD lets clients compare validators before they download the catalog.
        authenticated.MapMethods("/catalog", ["GET", "HEAD"], async (HttpContext context, CatalogService catalog, CancellationToken cancellationToken) =>
        {
            var document = await catalog.CatalogBytesAsync(context.MarketplaceIdentity(), cancellationToken);
            return Unchanged(context, document.Digest, "application/json", document.Bytes.Length, "private, no-cache") ?? Results.Bytes(document.Bytes, "application/json");
        }).WithName("Catalog").Produces<CatalogDocument>(200, "application/json");

        authenticated.MapGet("/packages/{ns}/{packageId}", async (string ns, string packageId, HttpContext context, CatalogService catalog, CancellationToken cancellationToken) =>
            TypedResults.Ok(await catalog.DetailAsync(context.MarketplaceIdentity(), ns, packageId, cancellationToken)))
            .WithName("Package").ProducesProblem(404);

        // Streamed from the store at exactly the stored path, so a version kept under ….alt.zip downloads too.
        authenticated.MapMethods("/packages/{ns}/{packageId}/versions/{version}/archive", ["GET", "HEAD"], async (string ns, string packageId, string version, HttpContext context, AccessService access, IArtifactStore store, CancellationToken cancellationToken) =>
        {
            var stored = await ReadableVersionAsync(context, access, ns, packageId, version, cancellationToken);
            context.Response.Headers[HeaderNames.ContentDisposition] = $"attachment; filename=\"{ns}-{packageId}-{stored.Version}.zip\"";
            return Unchanged(context, stored.ArchiveDigest, "application/zip", stored.SizeBytes, ImmutableCache)
                ?? Results.Stream(await store.OpenReadAsync(stored.StoragePath, cancellationToken), "application/zip");
        }).WithName("VersionArchive").Produces(200, contentType: "application/zip").ProducesProblem(403).ProducesProblem(404);

        authenticated.MapGet("/packages/{ns}/{packageId}/versions/{version}/files", async (string ns, string packageId, string version, HttpContext context, AccessService access, IArtifactStore store, CancellationToken cancellationToken) =>
        {
            var stored = await ReadableVersionAsync(context, access, ns, packageId, version, cancellationToken);
            return TypedResults.Ok(ListFiles(await store.GetAsync(stored.StoragePath, cancellationToken)));
        }).WithName("PackageFiles").ProducesProblem(403).ProducesProblem(404);

        authenticated.MapGet("/packages/{ns}/{packageId}/versions/{version}/files/{**path}", async (string ns, string packageId, string version, string path, HttpContext context, AccessService access, IArtifactStore store, CancellationToken cancellationToken) =>
        {
            var stored = await ReadableVersionAsync(context, access, ns, packageId, version, cancellationToken);
            return await FileAsync(await store.GetAsync(stored.StoragePath, cancellationToken), path, $"{path} in {ns}/{packageId} {version}", cancellationToken);
        }).WithName("PackageFile").Produces(200, contentType: "text/plain").Produces(200, contentType: "application/octet-stream").ProducesProblem(403).ProducesProblem(404);

        authenticated.MapGet("/packages/{ns}/{packageId}/export/cowork", async (string ns, string packageId, HttpContext context, CoworkExporter cowork, CancellationToken cancellationToken) =>
        {
            var export = await cowork.PackageAsync(context.MarketplaceIdentity(), ns, packageId, cancellationToken);
            return Results.File(export.Bytes, "application/zip", export.FileName);
        }).WithName("ExportPackageCowork").Produces(200, contentType: "application/zip").ProducesProblem(404);

        authenticated.MapGet("/bundles/{ns}/{id}/export/cowork", async (string ns, string id, HttpContext context, CoworkExporter cowork, CancellationToken cancellationToken) =>
        {
            var export = await cowork.BundleAsync(context.MarketplaceIdentity(), ns, id, cancellationToken);
            return Results.File(export.Bytes, "application/zip", export.FileName);
        }).WithName("ExportBundleCowork").Produces(200, contentType: "application/zip").ProducesProblem(404);

        authenticated.MapPost("/packages/{ns}/{packageId}/versions", async Task<Results<Created<PublishedVersion>, Ok<PublishedVersion>, Ok<DryRunView>>> (string ns, string packageId, HttpContext context, PublishService publish, CancellationToken cancellationToken) =>
        {
            var identity = context.MarketplaceIdentity();
            PublishService.CheckTarget(identity, ns, packageId);
            var (form, upload) = await ReadUploadAsync(context, ns, packageId, cancellationToken);
            var visibility = Optional(form["visibility"]) switch
            {
                null => (Visibility?)null,
                "inherit" => Visibility.Inherit,
                "public" => Visibility.Public,
                "private" => Visibility.Private,
                var other => throw new ProblemException(422, $"Who can install it is inherit, public, or private, not {other}."),
            };
            var archive = await publish.PrepareUploadAsync(upload, cancellationToken);
            var tags = PublishService.NormalizeTags(form["tags"].ToString().Split(',', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries));
            var version = Optional(form["version"]) ?? await publish.NextVersionAsync(ns, packageId, cancellationToken);
            var request = new PublishRequest(ns, packageId, version, tags, Optional(form["changelog"]), archive, visibility);
            if (Optional(form["dryRun"]) is "true")
            {
                return TypedResults.Ok(await publish.DryRunAsync(identity, request, cancellationToken));
            }

            var (published, created) = await publish.PublishAsync(identity, request, cancellationToken);
            return created ? TypedResults.Created($"{Prefix}/packages/{ns}/{packageId}", published) : TypedResults.Ok(published);
        })
            .WithName("Publish")
            .DisableAntiforgery()
            .WithMetadata(new RequestSizeLimitAttribute(MaxUploadRequestBytes))
            .ProducesProblem(403).ProducesProblem(409).ProducesProblem(413).ProducesProblem(415).ProducesProblem(422).ProducesProblem(503);

        // CI publishes a whole repository at once: every package whose files changed goes out as its next patch.
        authenticated.MapPost("/namespaces/{ns}/publish-repo", async Task<Results<Ok<RepositoryPublish>, UnprocessableEntity<RepositoryPublish>, ContentHttpResult>> (string ns, HttpContext context, RepositoryPublishService repository, CancellationToken cancellationToken) =>
        {
            var form = await ReadFormAsync(context, "Upload with multipart/form-data: the repository as a zip in archive, plus optional dryRun, prune, sourceRepoUrl, sourceBranch, sourceCommit, and changelog.", cancellationToken);
            if (form.Files.GetFile("archive") is not { Length: > 0 } file)
            {
                throw new ProblemException(422, "The form has no archive. Send the repository as a zip, for example from git archive --format=zip HEAD.");
            }

            if (file.Length > ArchiveInspector.MaxArchiveBytes)
            {
                throw new ProblemException(413, $"The repository is larger than the {ArchiveInspector.MaxArchiveBytes / 1024 / 1024} MB limit. Archive only the folder that holds the skills.");
            }

            var report = await repository.PublishAsync(
                context.MarketplaceIdentity(),
                new RepositoryRequest(
                    ns,
                    await ReadAllAsync(file, cancellationToken),
                    Optional(form["dryRun"]) is "true",
                    Optional(form["prune"]) is "true",
                    Optional(form["sourceRepoUrl"]),
                    Optional(form["sourceBranch"]),
                    Optional(form["sourceCommit"]),
                    Optional(form["changelog"])),
                cancellationToken);
            var status = report.Failed ? StatusCodes.Status422UnprocessableEntity : StatusCodes.Status200OK;
            if (context.Request.GetTypedHeaders().Accept.Any(accept => accept.MediaType.Equals("text/markdown", StringComparison.OrdinalIgnoreCase)))
            {
                return TypedResults.Text(repository.Markdown(report), "text/markdown", Encoding.UTF8, status);
            }

            return report.Failed ? TypedResults.UnprocessableEntity(report) : TypedResults.Ok(report);
        })
            .WithName("PublishRepository")
            .DisableAntiforgery()
            .WithMetadata(new RequestSizeLimitAttribute(MaxUploadRequestBytes))
            .ProducesProblem(403).ProducesProblem(413).ProducesProblem(415).ProducesProblem(503);

        authenticated.MapPut("/packages/{ns}/{packageId}/versions/{version}/yank", async Task<NoContent> (string ns, string packageId, string version, HttpContext context, PublishService publish, CancellationToken cancellationToken) =>
        {
            await publish.SetYankedAsync(context.MarketplaceIdentity(), ns, packageId, version, yanked: true, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("Yank").ProducesProblem(403).ProducesProblem(404);

        authenticated.MapDelete("/packages/{ns}/{packageId}/versions/{version}/yank", async Task<NoContent> (string ns, string packageId, string version, HttpContext context, PublishService publish, CancellationToken cancellationToken) =>
        {
            await publish.SetYankedAsync(context.MarketplaceIdentity(), ns, packageId, version, yanked: false, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("Unyank").ProducesProblem(403).ProducesProblem(404);

        authenticated.MapPut("/packages/{ns}/{packageId}/revoke", async Task<NoContent> (string ns, string packageId, HttpContext context, PublishService publish, CancellationToken cancellationToken) =>
        {
            await publish.SetRevokedAsync(context.MarketplaceIdentity(), ns, packageId, revoked: true, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("Revoke").ProducesProblem(403).ProducesProblem(404);

        authenticated.MapDelete("/packages/{ns}/{packageId}/revoke", async Task<NoContent> (string ns, string packageId, HttpContext context, PublishService publish, CancellationToken cancellationToken) =>
        {
            await publish.SetRevokedAsync(context.MarketplaceIdentity(), ns, packageId, revoked: false, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("Unrevoke").ProducesProblem(403).ProducesProblem(404);

        authenticated.MapPut("/packages/{ns}/{packageId}/deprecation", async Task<NoContent> (string ns, string packageId, DeprecationRequest request, HttpContext context, PublishService publish, CancellationToken cancellationToken) =>
        {
            await publish.SetDeprecationAsync(context.MarketplaceIdentity(), ns, packageId, new Deprecation(Blank(request.ReplacedBy), Blank(request.Message)), cancellationToken);
            return TypedResults.NoContent();
        }).WithName("Deprecate").ProducesProblem(403).ProducesProblem(404).ProducesProblem(422);

        authenticated.MapDelete("/packages/{ns}/{packageId}/deprecation", async Task<NoContent> (string ns, string packageId, HttpContext context, PublishService publish, CancellationToken cancellationToken) =>
        {
            await publish.SetDeprecationAsync(context.MarketplaceIdentity(), ns, packageId, null, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("Undeprecate").ProducesProblem(403).ProducesProblem(404);

        authenticated.MapPost("/packages/{ns}/{packageId}/detach-git", async Task<NoContent> (string ns, string packageId, HttpContext context, PublishService publish, CancellationToken cancellationToken) =>
        {
            await publish.DetachGitAsync(context.MarketplaceIdentity(), ns, packageId, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("DetachGit").ProducesProblem(403).ProducesProblem(404);

        authenticated.MapDelete("/packages/{ns}/{packageId}", async Task<NoContent> (string ns, string packageId, HttpContext context, PublishService publish, CancellationToken cancellationToken) =>
        {
            await publish.DeleteAsync(context.MarketplaceIdentity(), ns, packageId, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("DeletePackage").ProducesProblem(403).ProducesProblem(404).ProducesProblem(409);

        authenticated.MapPost("/packages/{ns}/{packageId}/feedback", async Task<Created<FeedbackCreated>> (string ns, string packageId, FeedbackRequest request, HttpContext context, FeedbackService feedback, CancellationToken cancellationToken) =>
        {
            var created = await feedback.CreateAsync(context.MarketplaceIdentity(), ns, packageId, request, cancellationToken);
            return TypedResults.Created($"{Prefix}/feedback/{created.Id}", created);
        }).WithName("SendFeedback").ProducesProblem(403).ProducesProblem(404).ProducesProblem(422).ProducesProblem(429);

        authenticated.MapGet("/packages/{ns}/{packageId}/feedback", async (string ns, string packageId, HttpContext context, FeedbackService feedback, CancellationToken cancellationToken) =>
            TypedResults.Ok(await feedback.ListAsync(context.MarketplaceIdentity(), ns, packageId, cancellationToken)))
            .WithName("Feedback").ProducesProblem(404);

        authenticated.MapPatch("/feedback/{id:long}", async (long id, FeedbackStatusRequest request, HttpContext context, FeedbackService feedback, CancellationToken cancellationToken) =>
            TypedResults.Ok(await feedback.SetStatusAsync(context.MarketplaceIdentity(), id, request, cancellationToken)))
            .WithName("SetFeedbackStatus").ProducesProblem(403).ProducesProblem(404).ProducesProblem(422);

        // A problem with a package (malware, a leaked secret, abuse) goes to the marketplace admins.
        authenticated.MapPost("/packages/{ns}/{packageId}/reports", async Task<Accepted> (string ns, string packageId, ReportRequest report, HttpContext context, MarketplaceDbContext db, AccessService access, NotificationService notifications, TimeProvider time, CancellationToken cancellationToken) =>
        {
            var reason = report.Reason?.Trim() ?? string.Empty;
            if (reason.Length is 0 or > MaxReportReason)
            {
                throw new ProblemException(422, $"A report needs a reason of up to {MaxReportReason:N0} characters.");
            }

            var identity = context.MarketplaceIdentity();
            var (package, _) = await access.VisiblePackageAsync(identity, ns, packageId, cancellationToken);
            var userId = identity.UserId!.Value;
            var now = time.GetUtcNow().UtcDateTime;
            await using var transaction = await db.Database.BeginTransactionAsync(cancellationToken);
            await db.LockNamespaceAsync(ns, cancellationToken);
            // A double click, or a retry of a report that went through, files it once.
            if (await db.Reports.AnyAsync(candidate => candidate.ReporterUserId == userId && candidate.PackageId == package.Id && candidate.Reason == reason && candidate.ResolvedAt == null && candidate.CreatedAt >= now.AddMinutes(-1), cancellationToken))
            {
                return TypedResults.Accepted((string?)null);
            }

            db.Reports.Add(new PackageReport { ReporterUserId = userId, PackageId = package.Id, Reason = reason, CreatedAt = now });
            notifications.Notify(await notifications.OwnersAsync(ns, cancellationToken), userId, "report.created", $"{identity.DisplayName} reported a problem with {package.Name}: {reason}", $"/p/{ns}/{packageId}");
            await db.SaveChangesAsync(cancellationToken);
            await transaction.CommitAsync(cancellationToken);
            notifications.Webhook($"{identity.DisplayName} reported a problem with {package.Name} ({package.CanonicalId}): {reason}", "/admin");
            return TypedResults.Accepted((string?)null);
        }).WithName("Report").ProducesProblem(404).ProducesProblem(422);

        authenticated.MapGet("/reports/mine", async (HttpContext context, MarketplaceDbContext db, CancellationToken cancellationToken) =>
        {
            var userId = context.MarketplaceIdentity().UserId ?? -1;
            return TypedResults.Ok(await Reports(db.Reports.Where(report => report.ReporterUserId == userId)).ToListAsync(cancellationToken));
        }).WithName("MyReports");

        // A package's publishers see the problems reported with it and close them once fixed; admins see every report.
        authenticated.MapGet("/packages/{ns}/{packageId}/reports", async (string ns, string packageId, HttpContext context, MarketplaceDbContext db, AccessService access, CancellationToken cancellationToken) =>
        {
            var identity = context.MarketplaceIdentity();
            var (package, _) = await access.VisiblePackageAsync(identity, ns, packageId, cancellationToken);
            if (!identity.Owns(ns))
            {
                throw new ProblemException(403, $"Only the publishers of {package.Name} see the problems reported with it.");
            }

            return TypedResults.Ok(await Reports(db.Reports.Where(report => report.PackageId == package.Id)).ToListAsync(cancellationToken));
        }).WithName("PackageReports").ProducesProblem(403).ProducesProblem(404);

        authenticated.MapPost("/reports/{id:long}/resolve", async Task<NoContent> (long id, HttpContext context, MarketplaceDbContext db, NotificationService notifications, TimeProvider time, CancellationToken cancellationToken) =>
        {
            await ResolveReportAsync(context, id, db, notifications, time, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("ResolvePackageReport").ProducesProblem(404).ProducesProblem(422);

        authenticated.MapGet("/mine", async (HttpContext context, MarketplaceDbContext db, AccessService access, BundleService bundles, EventsService events, CancellationToken cancellationToken) =>
        {
            var identity = context.MarketplaceIdentity();
            var namespaces = identity.Namespaces.ToArray();
            var packages = await db.Packages.AsNoTracking().Include(package => package.Versions)
                .Where(package => namespaces.Contains(package.Namespace))
                .OrderBy(package => package.Namespace).ThenBy(package => package.PackageId)
                .ToListAsync(cancellationToken);
            var publishers = await CatalogService.PublishersAsync(db, namespaces, cancellationToken);
            var rules = await access.RulesAsync(cancellationToken);
            var counts = await events.CountsAsync(cancellationToken);
            return TypedResults.Ok(new MineView(
                namespaces.Select(ns => SpaceView.From(identity, ns, publishers.GetValueOrDefault(ns)?.Publisher, rules)).ToArray(),
                packages.Select(package => MyPackageView.From(package, rules, counts.GetValueOrDefault(package.CanonicalId))).ToArray(),
                await bundles.MineAsync(identity, cancellationToken)));
        }).WithName("Mine");

        authenticated.MapPost("/events", async Task<Accepted<EventsAccepted>> (EventsBatch batch, HttpContext context, EventsService events, CancellationToken cancellationToken) =>
        {
            if (batch.Events is null)
            {
                throw new ProblemException(422, "The body has no events array.");
            }

            var accepted = await events.RecordAsync(context.MarketplaceIdentity(), batch, cancellationToken);
            return TypedResults.Accepted((string?)null, accepted);
        }).WithName("Events").ProducesProblem(400).ProducesProblem(422);

        authenticated.MapGet("/notifications", async (long? after, long? before, int? limit, HttpContext context, NotificationService notifications, CancellationToken cancellationToken) =>
            TypedResults.Ok(await notifications.ListAsync(context.MarketplaceIdentity(), after, before, limit, cancellationToken))).WithName("Notifications");

        authenticated.MapPost("/notifications/read", async Task<NoContent> (ReadRequest request, HttpContext context, NotificationService notifications, CancellationToken cancellationToken) =>
        {
            await notifications.ReadAsync(context.MarketplaceIdentity(), request.From ?? 0, request.UpTo ?? long.MaxValue, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("ReadNotifications");

        authenticated.MapGet("/stats/packages/{ns}/{packageId}", async (string ns, string packageId, HttpContext context, AccessService access, EventsService events, CancellationToken cancellationToken) =>
        {
            var (package, _) = await access.VisiblePackageAsync(context.MarketplaceIdentity(), ns, packageId, cancellationToken);
            return TypedResults.Ok(await events.PackageStatsAsync(package.CanonicalId, cancellationToken));
        }).WithName("PackageStats").ProducesProblem(404);

        // A space and a package or bundle in it, as two routes so the API document lists both.
        authenticated.MapGet("/access/{ns}", async (string ns, HttpContext context, AccessService access, CancellationToken cancellationToken) =>
            TypedResults.Ok(await access.GetAsync(context.MarketplaceIdentity(), ns, null, cancellationToken)))
            .WithName("SpaceAccess").ProducesProblem(403).ProducesProblem(422);

        authenticated.MapGet("/access/{ns}/{id}", async (string ns, string id, HttpContext context, AccessService access, CancellationToken cancellationToken) =>
            TypedResults.Ok(await access.GetAsync(context.MarketplaceIdentity(), ns, id, cancellationToken)))
            .WithName("Access").ProducesProblem(403).ProducesProblem(422);

        authenticated.MapPut("/access/{ns}", async (string ns, ShareRequest request, HttpContext context, AccessService access, CancellationToken cancellationToken) =>
            TypedResults.Ok(await access.SetAsync(context.MarketplaceIdentity(), ns, null, request, cancellationToken)))
            .WithName("SetSpaceAccess").ProducesProblem(403).ProducesProblem(404).ProducesProblem(409).ProducesProblem(422);

        authenticated.MapPut("/access/{ns}/{id}", async (string ns, string id, ShareRequest request, HttpContext context, AccessService access, CancellationToken cancellationToken) =>
            TypedResults.Ok(await access.SetAsync(context.MarketplaceIdentity(), ns, id, request, cancellationToken)))
            .WithName("SetAccess").ProducesProblem(403).ProducesProblem(404).ProducesProblem(409).ProducesProblem(422);

        MapTeams(authenticated);
        MapBundlesAndTokens(authenticated);
        MapAdmin(authenticated.MapGroup("/admin").RequireAuthorization(AdminPolicy));
        return app;
    }

    private static void MapTeams(RouteGroupBuilder authenticated)
    {
        authenticated.MapPost("/teams", async Task<Created<TeamView>> (CreateTeamRequest request, HttpContext context, TeamService teams, CancellationToken cancellationToken) =>
        {
            var team = await teams.CreateAsync(context.MarketplaceIdentity(), request, cancellationToken);
            return TypedResults.Created($"{Prefix}/teams/{team.Namespace}", team);
        }).WithName("CreateTeam").ProducesProblem(409).ProducesProblem(422);

        authenticated.MapGet("/teams", async (HttpContext context, TeamService teams, CancellationToken cancellationToken) =>
            TypedResults.Ok(await teams.ListAsync(context.MarketplaceIdentity(), cancellationToken))).WithName("Teams");

        authenticated.MapGet("/teams/{ns}", async (string ns, HttpContext context, TeamService teams, CancellationToken cancellationToken) =>
            TypedResults.Ok(await teams.GetAsync(context.MarketplaceIdentity(), ns, cancellationToken)))
            .WithName("Team").ProducesProblem(404);

        authenticated.MapPut("/teams/{ns}", async (string ns, RenameTeamRequest request, HttpContext context, TeamService teams, CancellationToken cancellationToken) =>
            TypedResults.Ok(await teams.RenameAsync(context.MarketplaceIdentity(), ns, request, cancellationToken)))
            .WithName("RenameTeam").ProducesProblem(403).ProducesProblem(404).ProducesProblem(422);

        authenticated.MapPut("/teams/{ns}/members", async (string ns, MemberRequest request, HttpContext context, TeamService teams, CancellationToken cancellationToken) =>
            TypedResults.Ok(await teams.SetMemberAsync(context.MarketplaceIdentity(), ns, request, cancellationToken)))
            .WithName("SetTeamMember").ProducesProblem(403).ProducesProblem(404).ProducesProblem(409).ProducesProblem(422);

        authenticated.MapDelete("/teams/{ns}/members", async Task<NoContent> (string ns, string? account, HttpContext context, TeamService teams, CancellationToken cancellationToken) =>
        {
            await teams.RemoveMemberAsync(context.MarketplaceIdentity(), ns, account, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("RemoveTeamMember").ProducesProblem(403).ProducesProblem(404).ProducesProblem(409);

        authenticated.MapPut("/teams/{ns}/groups", async (string ns, GroupRequest request, HttpContext context, TeamService teams, CancellationToken cancellationToken) =>
            TypedResults.Ok(await teams.SetGroupAsync(context.MarketplaceIdentity(), ns, request, cancellationToken)))
            .WithName("SetTeamGroup").ProducesProblem(403).ProducesProblem(404).ProducesProblem(422);

        authenticated.MapDelete("/teams/{ns}/groups/{group}", async Task<NoContent> (string ns, string group, HttpContext context, TeamService teams, CancellationToken cancellationToken) =>
        {
            await teams.RemoveGroupAsync(context.MarketplaceIdentity(), ns, group, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("RemoveTeamGroup").ProducesProblem(403).ProducesProblem(404);

        authenticated.MapPut("/teams/{ns}/starter-kit", async (string ns, StarterKitRequest request, HttpContext context, TeamService teams, CancellationToken cancellationToken) =>
            TypedResults.Ok(await teams.SetStarterKitAsync(context.MarketplaceIdentity(), ns, request, cancellationToken)))
            .WithName("SetStarterKit").ProducesProblem(403).ProducesProblem(404).ProducesProblem(422);

        authenticated.MapPut("/teams/{ns}/oidc-publishers", async (string ns, OidcPublisherRequest request, HttpContext context, TeamService teams, CancellationToken cancellationToken) =>
            TypedResults.Ok(await teams.AddOidcPublisherAsync(context.MarketplaceIdentity(), ns, request, cancellationToken)))
            .WithName("AddOidcPublisher").ProducesProblem(403).ProducesProblem(404).ProducesProblem(422);

        authenticated.MapDelete("/teams/{ns}/oidc-publishers", async Task<NoContent> (string ns, string subject, HttpContext context, TeamService teams, CancellationToken cancellationToken) =>
        {
            await teams.RemoveOidcPublisherAsync(context.MarketplaceIdentity(), ns, subject, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("RemoveOidcPublisher").ProducesProblem(403).ProducesProblem(404);

        authenticated.MapDelete("/teams/{ns}", async Task<NoContent> (string ns, HttpContext context, TeamService teams, CancellationToken cancellationToken) =>
        {
            await teams.DeleteAsync(context.MarketplaceIdentity(), ns, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("DeleteTeam").ProducesProblem(403).ProducesProblem(404).ProducesProblem(409);

        authenticated.MapGet("/teams/{ns}/feedback", async (string ns, string? status, int? limit, long? before, HttpContext context, FeedbackService feedback, CancellationToken cancellationToken) =>
            TypedResults.Ok(await feedback.TeamAsync(context.MarketplaceIdentity(), ns, status, limit, before, cancellationToken)))
            .WithName("TeamFeedback").ProducesProblem(403).ProducesProblem(404).ProducesProblem(422);

        authenticated.MapGet("/directory", async (string? q, HttpContext context, TeamService teams, CancellationToken cancellationToken) =>
            TypedResults.Ok(await teams.DirectoryAsync(context.MarketplaceIdentity(), q, cancellationToken))).WithName("Directory");
    }

    private static void MapBundlesAndTokens(RouteGroupBuilder authenticated)
    {
        authenticated.MapPut("/bundles/{ns}/{id}", async (string ns, string id, BundleRequest request, HttpContext context, BundleService bundles, CancellationToken cancellationToken) =>
            TypedResults.Ok(await bundles.SaveAsync(context.MarketplaceIdentity(), ns, id, request, cancellationToken)))
            .WithName("SaveBundle").ProducesProblem(403).ProducesProblem(409).ProducesProblem(422);

        authenticated.MapGet("/bundles/{ns}/{id}", async (string ns, string id, HttpContext context, BundleService bundles, CancellationToken cancellationToken) =>
            TypedResults.Ok(await bundles.GetAsync(context.MarketplaceIdentity(), ns, id, cancellationToken)))
            .WithName("Bundle").ProducesProblem(404);

        authenticated.MapGet("/bundles/{ns}/{id}/access-check", async (string ns, string id, string? with, HttpContext context, BundleService bundles, CancellationToken cancellationToken) =>
            TypedResults.Ok(await bundles.AccessCheckAsync(context.MarketplaceIdentity(), ns, id, with, cancellationToken)))
            .WithName("BundleAccessCheck").ProducesProblem(403).ProducesProblem(404);

        authenticated.MapDelete("/bundles/{ns}/{id}", async Task<NoContent> (string ns, string id, HttpContext context, BundleService bundles, CancellationToken cancellationToken) =>
        {
            await bundles.DeleteAsync(context.MarketplaceIdentity(), ns, id, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("DeleteBundle").ProducesProblem(403).ProducesProblem(404);

        authenticated.MapPost("/tokens", async Task<Created<CreatedToken>> (CreateTokenRequest request, HttpContext context, TokenService tokens, CancellationToken cancellationToken) =>
        {
            var token = await tokens.CreateAsync(context.MarketplaceIdentity(), request, cancellationToken);
            return TypedResults.Created($"{Prefix}/tokens/{token.Id}", token);
        }).WithName("CreateToken").ProducesProblem(403).ProducesProblem(404).ProducesProblem(422);

        authenticated.MapGet("/tokens", async (string? @namespace, HttpContext context, TokenService tokens, CancellationToken cancellationToken) =>
            TypedResults.Ok(await tokens.ListAsync(context.MarketplaceIdentity(), @namespace, cancellationToken)))
            .WithName("Tokens").ProducesProblem(403).ProducesProblem(404);

        authenticated.MapDelete("/tokens/{id:int}", async Task<NoContent> (int id, HttpContext context, TokenService tokens, CancellationToken cancellationToken) =>
        {
            await tokens.RevokeAsync(context.MarketplaceIdentity(), id, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("RevokeToken").ProducesProblem(404);
    }

    private static void MapAdmin(RouteGroupBuilder admin)
    {
        admin.MapGet("/summary", async (EventsService events, CancellationToken cancellationToken) =>
            TypedResults.Ok(await events.AdminSummaryAsync(cancellationToken))).WithName("AdminSummary");

        admin.MapGet("/reports", async (MarketplaceDbContext db, CancellationToken cancellationToken) =>
            TypedResults.Ok(await Reports(db.Reports).ToListAsync(cancellationToken)))
            .WithName("AdminReports");

        admin.MapPost("/reports/{id:long}/resolve", async Task<NoContent> (long id, HttpContext context, MarketplaceDbContext db, NotificationService notifications, TimeProvider time, CancellationToken cancellationToken) =>
        {
            await ResolveReportAsync(context, id, db, notifications, time, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("ResolveReport").ProducesProblem(404).ProducesProblem(422);

        admin.MapGet("/packages/{ns}/{packageId}/installs", async (string ns, string packageId, string? format, EventsService events, CancellationToken cancellationToken) =>
        {
            var installs = await events.InstallsAsync($"{ns}/{packageId}", cancellationToken);
            return format == "csv"
                ? Csv($"{ns}-{packageId}-installs.csv", [["account", "device", "version", "clientVersion", "environment", "lastSeenAt"]], installs.Select(install => new[] { install.Account, install.Device, install.Version ?? string.Empty, install.ClientVersion, install.Environment ?? string.Empty, install.LastSeenAt.ToString("O") }))
                : Results.Ok(installs);
        }).WithName("PackageInstalls").Produces<InstallView[]>(200);

        admin.MapGet("/audit", async (long? before, int? limit, string? format, MarketplaceDbContext db, CancellationToken cancellationToken) =>
        {
            var events = await db.AuditEvents.AsNoTracking()
                .Where(audit => before == null || audit.Id < before)
                .OrderByDescending(audit => audit.Id)
                .Take(Math.Clamp(limit ?? 100, 1, 1000))
                .Select(audit => new AuditView(audit.Id, audit.At, audit.Actor, audit.Action, audit.Target, audit.Detail))
                .ToListAsync(cancellationToken);
            return format == "csv"
                ? Csv("audit.csv", [["id", "at", "actor", "action", "target", "detail"]], events.Select(audit => new[] { audit.Id.ToString(System.Globalization.CultureInfo.InvariantCulture), audit.At.ToString("O"), audit.Actor, audit.Action, audit.Target, audit.Detail ?? string.Empty }))
                : Results.Ok(events);
        }).WithName("Audit").Produces<AuditView[]>(200);

        admin.MapGet("/blocks", async (MarketplaceDbContext db, CancellationToken cancellationToken) =>
            TypedResults.Ok(await db.Blocks.AsNoTracking().OrderBy(block => block.User.Account)
                .Select(block => new BlockView(block.User.Account, block.BlockedBy, block.BlockedAt, block.Reason))
                .ToListAsync(cancellationToken)))
            .WithName("Blocks");

        admin.MapPut("/blocks/{account}", async Task<NoContent> (string account, HttpContext context, MarketplaceDbContext db, UserDirectory users, IOptions<AuthOptions> auth, TimeProvider time, CancellationToken cancellationToken) =>
        {
            account = account.Trim();
            var reason = context.Request.HasJsonContentType() ? (await context.Request.ReadFromJsonAsync<BlockRequest>(cancellationToken))?.Reason?.Trim() : null;
            if (account.Length is 0 or > AccessService.MaxEntryLength || reason is { Length: > 1024 })
            {
                throw new ProblemException(422, $"Name the account (up to {AccessService.MaxEntryLength} characters) and, optionally, a reason of up to 1,024.");
            }

            var identity = context.MarketplaceIdentity();
            // A block never stops an admin from writing and would only hide their space, so it is refused. An admin
            // through Auth:AdminGroup is known only when they sign in, so this catches the caller and the listed ones.
            if (auth.Value.AdminAccounts.Append(identity.Account).Any(admin => AccountKey.Matches(account, admin) || AccountKey.Matches(admin, account)))
            {
                throw new ProblemException(422, $"{account} is a marketplace admin, and admins can't be blocked. Take them off Auth:AdminAccounts first.");
            }

            var user = await users.NameAsync(account, cancellationToken);
            var now = time.GetUtcNow().UtcDateTime;
            reason = reason is { Length: > 0 } ? reason : null;
            await db.Database.ExecuteSqlAsync(
                $"""INSERT INTO "Blocks" ("UserId", "BlockedBy", "BlockedAt", "Reason") VALUES ({user.Id}, {identity.Account}, {now}, {reason}) ON CONFLICT ("UserId") DO UPDATE SET "BlockedBy" = EXCLUDED."BlockedBy", "BlockedAt" = EXCLUDED."BlockedAt", "Reason" = EXCLUDED."Reason" """,
                cancellationToken);
            db.Audit(identity.Account, "block", user.Account, reason, now);
            await db.SaveChangesAsync(cancellationToken);
            return TypedResults.NoContent();
        }).WithName("Block").ProducesProblem(422);

        admin.MapDelete("/blocks/{account}", async Task<NoContent> (string account, HttpContext context, MarketplaceDbContext db, TimeProvider time, CancellationToken cancellationToken) =>
        {
            var key = AccountKey.Canonical(account);
            var blocks = await db.Blocks.Include(block => block.User)
                .Where(block => block.User.Key == key || (!key.Contains('\\') && block.User.Key.EndsWith("\\" + key)))
                .ToListAsync(cancellationToken);
            if (blocks.Count == 0)
            {
                throw ProblemException.NotFound($"A block on {account}");
            }

            db.Blocks.RemoveRange(blocks);
            db.Audit(context.MarketplaceIdentity().Account, "unblock", blocks[0].User.Account, null, time.GetUtcNow().UtcDateTime);
            await db.SaveChangesAsync(cancellationToken);
            return TypedResults.NoContent();
        }).WithName("Unblock").ProducesProblem(404);

        admin.MapDelete("/packages/{ns}/{packageId}/versions/{version}", async Task<NoContent> (string ns, string packageId, string version, HttpContext context, PublishService publish, CancellationToken cancellationToken) =>
        {
            await publish.PurgeAsync(context.MarketplaceIdentity(), ns, packageId, version, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("PurgeVersion").ProducesProblem(404).ProducesProblem(502);

        admin.MapPut("/namespaces/{ns}/owner", async Task<NoContent> (string ns, TransferRequest request, HttpContext context, TeamService teams, CancellationToken cancellationToken) =>
        {
            await teams.TransferAsync(context.MarketplaceIdentity(), ns, request, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("TransferNamespace").ProducesProblem(404).ProducesProblem(409).ProducesProblem(422);

        admin.MapGet("/reviews", async (PublishService publish, CancellationToken cancellationToken) =>
            TypedResults.Ok(await publish.PublicReviewsAsync(cancellationToken))).WithName("Reviews");

        admin.MapPost("/reviews/{ns}/{packageId}", async Task<NoContent> (string ns, string packageId, ReviewRequest review, HttpContext context, PublishService publish, CancellationToken cancellationToken) =>
        {
            var approve = review.Decision switch
            {
                "approve" => true,
                "reject" or "decline" => false,
                _ => throw new ProblemException(422, "The decision is approve or reject."),
            };
            if (review.Version is not { Length: > 0 } version)
            {
                throw new ProblemException(422, "Name the version you reviewed; an approval covers that version only.");
            }

            await publish.DecideAsync(context.MarketplaceIdentity(), ns, packageId, version, approve, review.Note, cancellationToken);
            return TypedResults.NoContent();
        }).WithName("Review").ProducesProblem(404).ProducesProblem(409).ProducesProblem(422);
    }

    /// <summary><see cref="ArtifactStore"/> is <c>ok</c> or <c>error</c>; <see cref="Ldap"/> is <c>ok</c>, <c>error</c>, or <c>off</c> when no LDAP domain is set.</summary>
    public sealed record HealthView(string ServerVersion, string MinimumClientVersion, string LatestClientVersion, string Environment, IReadOnlyList<string> AuthSchemes, bool AdGroups, string ArtifactStore, string Ldap);

    private sealed record HealthProbe(DateTime At, string ArtifactStore, string Ldap);

    private static HealthProbe? _probe;

    /// <summary>
    /// <see cref="App"/> is null when the person's desktop app has not reported for 30 days. <see cref="Token"/> is set
    /// when a scoped token signed in.
    /// </summary>
    public sealed record MeView(
        string Account,
        string Namespace,
        string DisplayName,
        IReadOnlyList<string> Namespaces,
        bool Admin,
        IReadOnlyList<string> Groups,
        IReadOnlyList<TeamMembership> Teams,
        AppView? App,
        int ReportsWaiting,
        int OpenFeedback,
        int UnreadNotifications,
        TokenAccess? Token);

    public sealed record ReportRequest(string? Reason);

    public sealed record ReportView(long Id, string Account, string PackageId, string Reason, DateTime CreatedAt, DateTime? ResolvedAt, string? ResolvedBy, string? Note);

    public sealed record ResolveRequest(string? Note);

    public sealed record AuditView(long Id, DateTime At, string Actor, string Action, string Target, string? Detail);

    public sealed record BlockView(string Account, string BlockedBy, DateTime BlockedAt, string? Reason);

    public sealed record BlockRequest(string? Reason);

    public sealed record DeprecationRequest(string? ReplacedBy, string? Message);

    /// <summary>An admin's verdict on one version's MCP servers: <c>approve</c>, or <c>reject</c> with a note the publishers see.</summary>
    public sealed record ReviewRequest(string Decision, string? Note, string? Version = null);

    public sealed record PackageFile(string Path, long Size);

    /// <summary><see cref="Role"/> is <c>owner</c> or <c>member</c>: a person owns their own space, and admins own <c>official</c>.</summary>
    public sealed record SpaceView(string Namespace, string DisplayName, string Lane, Visibility Visibility, string Role)
    {
        public static SpaceView From(MarketplaceIdentity identity, string ns, Publisher? publisher, IReadOnlyDictionary<string, Rule> rules)
        {
            var lane = IdentityResolver.Lane(ns, publisher);
            var owner = lane switch
            {
                "team" => identity.IsTeamOwner(ns),
                "official" => identity.IsAdmin,
                _ => true,
            };
            var displayName = lane == "personal" ? identity.DisplayName : publisher?.DisplayName ?? "Official";
            return new SpaceView(ns, displayName, lane, AccessService.Effective(rules, ns, null).Private ? Visibility.Private : Visibility.Public, owner ? "owner" : "member");
        }
    }

    /// <summary>A package the caller publishes, for their dashboard: the newest version and whether its MCP servers wait for review.</summary>
    public sealed record MyPackageView(
        string Id,
        string Namespace,
        string PackageId,
        string Name,
        string? LiveVersion,
        string? Approval,
        bool Revoked,
        bool ManagedByGit,
        bool Deprecated,
        Visibility Visibility,
        Visibility Effective,
        int Installs,
        int ActiveUsers,
        DateTime UpdatedAt)
    {
        public static MyPackageView From(Package package, IReadOnlyDictionary<string, Rule> rules, (int Installs, int ActiveUsers) counts)
        {
            var live = PublishService.LatestVersion(package);
            return new MyPackageView(
                package.CanonicalId,
                package.Namespace,
                package.PackageId,
                package.Name,
                live?.Version,
                live is null ? null : PublishService.ApprovalText(live.McpApproval),
                package.RevokedAt is not null,
                package.ManagedByGit,
                package.DeprecatedAt is not null,
                rules.GetValueOrDefault(package.CanonicalId)?.Visibility ?? Visibility.Inherit,
                AccessService.Effective(rules, package.Namespace, package.PackageId).Private ? Visibility.Private : Visibility.Public,
                counts.Installs,
                counts.ActiveUsers,
                package.UpdatedAt);
        }
    }

    public sealed record MineView(SpaceView[] Spaces, MyPackageView[] Packages, BundleView[] Bundles);

    private static async Task<IFormCollection> ReadFormAsync(HttpContext context, string expected, CancellationToken cancellationToken)
    {
        if (!context.Request.HasFormContentType)
        {
            throw new ProblemException(415, expected);
        }

        try
        {
            return await context.Request.ReadFormAsync(cancellationToken);
        }
        catch (InvalidDataException error)
        {
            throw new ProblemException(400, $"The upload form could not be read: {error.Message}");
        }
    }

    private static async Task<byte[]> ReadAllAsync(IFormFile file, CancellationToken cancellationToken)
    {
        await using var stream = file.OpenReadStream();
        using var buffer = new MemoryStream((int)file.Length);
        await stream.CopyToAsync(buffer, cancellationToken);
        return buffer.ToArray();
    }

    /// <summary>Reads a publish form: an archive, or files with one paths value each, plus text fields.</summary>
    private static async Task<(IFormCollection Form, UploadRequest Upload)> ReadUploadAsync(HttpContext context, string ns, string packageId, CancellationToken cancellationToken)
    {
        var form = await ReadFormAsync(context, "Upload with multipart/form-data: an archive, or files with one paths value each, plus the other fields.", cancellationToken);
        var file = form.Files.GetFile("archive");
        var files = form.Files.GetFiles("files");
        var paths = form["paths"];
        if ((file is null || file.Length == 0) && files.Count == 0)
        {
            throw new ProblemException(422, "The form has no archive and no files.");
        }

        if (files.Count != paths.Count)
        {
            throw new ProblemException(422, $"Send one paths value for each file: the form has {files.Count} files and {paths.Count} paths.");
        }

        if ((file?.Length ?? 0) + files.Sum(upload => upload.Length) > ArchiveInspector.MaxArchiveBytes)
        {
            throw new ProblemException(413, $"The upload is larger than the {ArchiveInspector.MaxArchiveBytes / 1024 / 1024} MB limit.");
        }

        var bytes = file is { Length: > 0 } ? await ReadAllAsync(file, cancellationToken) : null;
        return (form, new UploadRequest(
            ns,
            packageId,
            files.Select((upload, index) => (paths[index] ?? string.Empty, upload)).ToArray(),
            bytes,
            Optional(form["name"]),
            Optional(form["description"])));
    }

    /// <summary>
    /// A version the caller may download: its publishers and team get any that is not purged; anyone else a
    /// version that is not withdrawn, and where their audience needs MCP review, one whose servers an admin approved
    /// (403 otherwise, so the client can say why).
    /// </summary>
    private static async Task<PackageVersion> ReadableVersionAsync(HttpContext context, AccessService access, string ns, string packageId, string versionText, CancellationToken cancellationToken)
    {
        var identity = context.MarketplaceIdentity();
        var (package, _) = await access.VisiblePackageAsync(identity, ns, packageId, cancellationToken);
        var version = package.Versions.SingleOrDefault(candidate => candidate.Version == versionText);
        var insider = identity.Insider(ns);
        if (version is null || version.PurgedAt is not null || !(insider || (!version.Yanked && package.RevokedAt is null)))
        {
            throw ProblemException.NotFound($"{ns}/{packageId} {versionText}");
        }

        var viewer = await access.ViewerAsync(identity, cancellationToken);
        if (!insider && version.McpApproval is McpApproval.Pending or McpApproval.Rejected && viewer.ReviewApplies(package) != false)
        {
            throw new ProblemException(403, $"The MCP servers in {package.Name} {version.Version} wait for an admin's review before they reach everyone. Install the version the catalog lists.");
        }

        return version;
    }

    private static PackageFile[] ListFiles(byte[] archive)
    {
        using var zip = ArchiveInspector.OpenZip(new MemoryStream(archive, writable: false));
        var prefix = ArchiveInspector.RootPrefix(zip.Entries.Select(entry => entry.FullName).ToArray());
        return zip.Entries
            .Where(entry => entry.FullName.StartsWith(prefix, StringComparison.Ordinal) && !entry.FullName.EndsWith('/'))
            .Select(entry => new PackageFile(entry.FullName[prefix.Length..], entry.Length))
            .OrderBy(file => file.Path, StringComparer.Ordinal)
            .ToArray();
    }

    /// <summary>One file of an archive: UTF-8 text up to <see cref="MaxFileView"/> inline, anything else as a download.</summary>
    private static async Task<IResult> FileAsync(byte[] archive, string path, string label, CancellationToken cancellationToken)
    {
        // Not disposed: the archive only wraps a MemoryStream, and a large entry streams from it after this returns.
        var zip = ArchiveInspector.OpenZip(new MemoryStream(archive, writable: false));
        var prefix = ArchiveInspector.RootPrefix(zip.Entries.Select(entry => entry.FullName).ToArray());
        var entry = zip.GetEntry(prefix + path);
        if (entry is null || entry.FullName.EndsWith('/'))
        {
            throw ProblemException.NotFound(label);
        }

        if (entry.Length > MaxFileView)
        {
            return Results.Stream(entry.Open(), "application/octet-stream", Path.GetFileName(path));
        }

        var bytes = new byte[entry.Length];
        await using (var stream = entry.Open())
        {
            await stream.ReadExactlyAsync(bytes, cancellationToken);
        }

        return IsText(bytes)
            ? Results.Bytes(bytes, "text/plain; charset=utf-8")
            : Results.File(bytes, "application/octet-stream", Path.GetFileName(path));
    }

    /// <summary>Reports, open first, newest first.</summary>
    /// <summary>Closes a problem report and tells its reporter, for an admin or one of the package's publishers.</summary>
    private static async Task ResolveReportAsync(HttpContext context, long id, MarketplaceDbContext db, NotificationService notifications, TimeProvider time, CancellationToken cancellationToken)
    {
        var note = context.Request.HasJsonContentType() ? (await context.Request.ReadFromJsonAsync<ResolveRequest>(cancellationToken))?.Note : null;
        note = string.IsNullOrWhiteSpace(note) ? null : note.Trim();
        if (note is { Length: > MaxReportReason })
        {
            throw new ProblemException(422, $"A note is at most {MaxReportReason:N0} characters.");
        }

        var identity = context.MarketplaceIdentity();
        var report = await db.Reports.Include(candidate => candidate.Package).SingleOrDefaultAsync(candidate => candidate.Id == id, cancellationToken);
        // Anyone but the package's publishers and the admins learns nothing about the report, not even that it exists.
        if (report is null || !identity.Owns(report.Package.Namespace))
        {
            throw ProblemException.NotFound($"Report {id}");
        }

        if (report.ResolvedAt is null)
        {
            report.ResolvedAt = time.GetUtcNow().UtcDateTime;
            report.ResolvedBy = identity.Account;
            report.Note = note;
            notifications.Notify([report.ReporterUserId], identity.UserId, "report.resolved", note is null ? $"Your report about {report.Package.Name} was resolved." : $"Your report about {report.Package.Name} was resolved: {note}", $"/p/{report.Package.CanonicalId}");
            db.Audit(identity.Account, "report.resolve", report.Package.CanonicalId, note, report.ResolvedAt.Value);
            await db.SaveChangesAsync(cancellationToken);
        }
    }

    private static IQueryable<ReportView> Reports(IQueryable<PackageReport> reports) =>
        reports.AsNoTracking()
            .OrderBy(report => report.ResolvedAt != null)
            .ThenByDescending(report => report.CreatedAt)
            .Take(200)
            .Select(report => new ReportView(report.Id, report.Reporter.Account, report.Package.Namespace + "/" + report.Package.PackageId, report.Reason, report.CreatedAt, report.ResolvedAt, report.ResolvedBy, report.Note));

    /// <summary>
    /// A 426 for a desktop app or CLI older than <c>Client:MinimumVersion</c>, from its
    /// <c>agent-plugins/x.y.z</c> User-Agent; null for anything else.
    /// </summary>
    public static ProblemException? TooOld(HttpRequest request, IServiceProvider services)
    {
        var agent = request.Headers.UserAgent.ToString().Split(' ').FirstOrDefault(token => token.StartsWith("agent-plugins/", StringComparison.Ordinal));
        var client = services.GetRequiredService<IOptions<ClientOptions>>().Value;
        if (agent is null || !SemVer.TryParse(agent["agent-plugins/".Length..], out var version) || !SemVer.TryParse(client.MinimumVersion, out var minimum) || version.CompareTo(minimum) >= 0)
        {
            return null;
        }

        var download = services.GetRequiredService<IOptions<ServerOptions>>().Value.PublicBaseUrl.TrimEnd('/') + "/#download";
        return new ProblemException(
            426,
            "Update Agent Plugins",
            detail: $"This version of Agent Plugins ({version}) is too old for the marketplace. Download {client.LatestVersion} from {download}.",
            extensions: new Dictionary<string, object?> { ["downloadUrl"] = download });
    }

    /// <summary>Binds to the LDAP domain the way Negotiate's group lookups do: <c>ok</c>, <c>error</c>, or <c>off</c>.</summary>
    private static string LdapStatus(AuthOptions auth, ILogger logger)
    {
        if (auth.LdapDomain is not { Length: > 0 } domain)
        {
            return "off";
        }

        try
        {
            var directory = new LdapDirectoryIdentifier(domain, fullyQualifiedDnsHostName: true, connectionless: false);
            using var connection = auth.LdapMachineAccountName is { Length: > 0 } name
                ? new LdapConnection(directory, new NetworkCredential(name, auth.LdapMachineAccountPassword))
                : new LdapConnection(directory);
            connection.SessionOptions.ProtocolVersion = 3;
            connection.Timeout = TimeSpan.FromSeconds(5);
            connection.Bind();
            return "ok";
        }
        catch (Exception error)
        {
            // Anything from DNS to a missing libldap means group lookups fail the same way.
            logger.LogWarning(error, "The LDAP health check could not bind to {Domain}.", domain);
            return "error";
        }
    }

    /// <summary>A CSV download; cells that a spreadsheet would run as a formula are quoted as text.</summary>
    private static IResult Csv(string fileName, IEnumerable<string[]> header, IEnumerable<string[]> rows)
    {
        static string Cell(string value)
        {
            if (value.Length > 0 && "=+-@\t\r".Contains(value[0]))
            {
                value = "'" + value;
            }

            return value.IndexOfAny([',', '"', '\n', '\r']) >= 0 ? $"\"{value.Replace("\"", "\"\"")}\"" : value;
        }

        var text = string.Concat(header.Concat(rows).Select(row => string.Join(',', row.Select(Cell)) + "\r\n"));
        return Results.File(Encoding.UTF8.GetBytes(text), "text/csv; charset=utf-8", fileName);
    }

    private static string? Optional(Microsoft.Extensions.Primitives.StringValues value) =>
        value.ToString() is { Length: > 0 } text ? text.Trim() : null;

    private static string? Blank(string? value) => string.IsNullOrWhiteSpace(value) ? null : value.Trim();

    /// <summary>UTF-8 without NUL bytes reads as text; anything else downloads.</summary>
    private static bool IsText(byte[] bytes)
    {
        if (Array.IndexOf(bytes, (byte)0) >= 0)
        {
            return false;
        }

        try
        {
            _ = StrictUtf8.GetCharCount(bytes);
            return true;
        }
        catch (DecoderFallbackException)
        {
            return false;
        }
    }

    private static readonly UTF8Encoding StrictUtf8 = new(encoderShouldEmitUTF8Identifier: false, throwOnInvalidBytes: true);

    /// <summary>
    /// Sets a strong ETag and <paramref name="cacheControl"/>, then answers a matching If-None-Match with 304 and a
    /// HEAD with headers only (<paramref name="length"/> when known). Null means the caller sends the body.
    /// </summary>
    private static IResult? Unchanged(HttpContext context, string digest, string contentType, long? length, string cacheControl)
    {
        var etag = $"\"{digest}\"";
        context.Response.Headers[HeaderNames.ETag] = etag;
        context.Response.Headers[HeaderNames.CacheControl] = cacheControl;
        if (context.Request.Headers.IfNoneMatch.Any(value => value is not null && value.Split(',').Select(tag => tag.Trim()).Any(tag => tag == etag || tag == "W/" + etag || tag == "*")))
        {
            return Results.StatusCode(304);
        }

        if (HttpMethods.IsHead(context.Request.Method))
        {
            context.Response.ContentLength = length;
            context.Response.ContentType = contentType;
            return Results.Empty;
        }

        return null;
    }
}

public static class HttpContextIdentityExtensions
{
    private const string Key = "marketplace.identity";

    /// <summary>Settles the caller once per request: their user row, personal namespace, teams, and block.</summary>
    public static async Task ResolveMarketplaceIdentityAsync(this HttpContext context)
    {
        var users = context.RequestServices.GetRequiredService<UserDirectory>();
        context.Items[Key] = await users.SettleAsync(context.User, context.RequestAborted);
    }

    public static MarketplaceIdentity MarketplaceIdentity(this HttpContext context) =>
        context.Items.TryGetValue(Key, out var cached) && cached is MarketplaceIdentity identity
            ? identity
            : throw new InvalidOperationException("The caller's identity is resolved by the authenticated route group's filter, which did not run.");
}
