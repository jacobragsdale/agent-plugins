using System.Text.Json;
using System.Text.Json.Nodes;
using Marketplace.Api.Access;
using Marketplace.Api.Auth;
using Marketplace.Api.Data;
using Marketplace.Api.Notifications;
using Microsoft.EntityFrameworkCore;

namespace Marketplace.Api.Packages;

/// <summary>
/// <see cref="Kind"/> is <c>bug</c> or <c>improvement</c>. <see cref="Context"/> is what the client knows without
/// asking: version, app, OS, client version, and an MCP test summary. Nothing else is kept from it.
/// </summary>
public sealed record FeedbackRequest(string? Kind, string? Text, JsonObject? Context);

public sealed record FeedbackCreated(long Id);

/// <summary><see cref="Status"/> is <c>open</c> or <c>resolved</c>.</summary>
public sealed record FeedbackStatusRequest(string? Status);

public sealed record FeedbackView(
    long Id,
    string PackageId,
    string Kind,
    string Text,
    JsonObject Context,
    string Status,
    string SubmittedBy,
    string SubmittedByName,
    DateTime CreatedAt,
    DateTime? ResolvedAt,
    string? ResolvedBy);

/// <summary>
/// One page of a team's feedback inbox, newest first. <see cref="NextBefore"/> is the <c>before</c> to ask for the next
/// page with, or null on the last one.
/// </summary>
public sealed record FeedbackPage(FeedbackView[] Items, long? NextBefore);

/// <summary>
/// Bug reports and improvement ideas from the people using a package (or their agents), for its publishers. A
/// publisher sees all of a package's feedback; anyone else sees what they sent.
/// </summary>
public sealed class FeedbackService(MarketplaceDbContext db, AccessService access, NotificationService notifications, TimeProvider timeProvider)
{
    public const int MaxText = 4000;
    public const int MaxPerHour = 20;
    private static readonly string[] ContextFields = ["version", "app", "os", "clientVersion", "environment", "mcpTest"];
    private static readonly string[] McpTestFields = ["ok", "errorKind", "httpStatus", "missingRuntime"];

    public async Task<FeedbackCreated> CreateAsync(MarketplaceIdentity identity, string ns, string packageId, FeedbackRequest request, CancellationToken cancellationToken)
    {
        if (identity.UserId is not { } userId)
        {
            throw new ProblemException(403, "Feedback comes from a person. Sign in to send it.");
        }

        var kind = request.Kind?.Trim().ToLowerInvariant() switch
        {
            "bug" => FeedbackKind.Bug,
            "improvement" => FeedbackKind.Improvement,
            var other => throw new ProblemException(422, $"Feedback is a bug or an improvement, not {other ?? "nothing"}."),
        };
        var text = request.Text?.Trim() ?? string.Empty;
        if (text.Length is 0 or > MaxText)
        {
            throw new ProblemException(422, $"Say what happened or what would help, in up to {MaxText:N0} characters.");
        }

        var (package, _) = await access.VisiblePackageAsync(identity, ns, packageId, cancellationToken);
        var now = timeProvider.GetUtcNow().UtcDateTime;
        if (await db.Feedback.CountAsync(item => item.SubmittedByUserId == userId && item.CreatedAt >= now.AddHours(-1), cancellationToken) >= MaxPerHour)
        {
            throw new ProblemException(429, $"You sent {MaxPerHour} pieces of feedback in the last hour. Try again later.");
        }

        // A double click, or an agent retrying, files it once.
        var duplicate = await db.Feedback.Where(item => item.SubmittedByUserId == userId && item.PackageId == package.Id && item.Text == text && item.CreatedAt >= now.AddMinutes(-5))
            .Select(item => (long?)item.Id)
            .FirstOrDefaultAsync(cancellationToken);
        if (duplicate is { } existing)
        {
            return new FeedbackCreated(existing);
        }

        var feedback = db.Feedback.Add(new Data.Feedback
        {
            PackageId = package.Id,
            SubmittedByUserId = userId,
            Kind = kind,
            Text = text,
            ContextJson = Context(request.Context).ToJsonString(),
            Status = FeedbackStatus.Open,
            CreatedAt = now,
        }).Entity;
        var what = kind == FeedbackKind.Bug ? "reported a bug in" : "suggested an improvement to";
        notifications.Notify(await notifications.OwnersAsync(ns, cancellationToken), userId, "feedback.created", $"{identity.DisplayName} {what} {package.Name}: {text}", $"/p/{ns}/{packageId}#feedback");
        await db.SaveChangesAsync(cancellationToken);
        return new FeedbackCreated(feedback.Id);
    }

    public const int DefaultPage = 50;
    public const int MaxPage = 200;

    /// <summary>
    /// Feedback across every package of team <paramref name="ns"/>, newest first, for its publishers, owners, and the
    /// admins. <paramref name="status"/> narrows it to <c>open</c> or <c>resolved</c>; <paramref name="before"/> is the
    /// previous page's <see cref="FeedbackPage.NextBefore"/>.
    /// </summary>
    public async Task<FeedbackPage> TeamAsync(MarketplaceIdentity identity, string ns, string? status, int? limit, long? before, CancellationToken cancellationToken)
    {
        var wanted = status?.Trim().ToLowerInvariant() switch
        {
            null or "" => (FeedbackStatus?)null,
            "open" => FeedbackStatus.Open,
            "resolved" => FeedbackStatus.Resolved,
            var other => throw new ProblemException(422, $"Feedback is open or resolved, not {other}."),
        };
        if (limit is < 1 or > MaxPage)
        {
            throw new ProblemException(422, $"A page holds 1 to {MaxPage} items.");
        }

        // An outsider can't tell a team from no team.
        if (!identity.Insider(ns) || !await db.Publishers.AnyAsync(publisher => publisher.Namespace == ns && publisher.Kind == PublisherKind.Team, cancellationToken))
        {
            throw ProblemException.NotFound($"The team {ns}");
        }

        if (!identity.Owns(ns))
        {
            throw new ProblemException(403, "Only the team's publishers and owners read its feedback.");
        }

        var take = limit ?? DefaultPage;
        var query = db.Feedback.AsNoTracking().Include(item => item.SubmittedBy).Include(item => item.Package).Where(item => item.Package.Namespace == ns);
        if (wanted is { } only)
        {
            query = query.Where(item => item.Status == only);
        }

        if (before is { } cursor)
        {
            query = query.Where(item => item.Id < cursor);
        }

        // Ids grow with time, so the id is both the newest-first order and a cursor that never skips or repeats.
        var items = await query.OrderByDescending(item => item.Id).Take(take + 1).ToListAsync(cancellationToken);
        var page = items.Take(take).Select(item => View(item, item.Package.CanonicalId)).ToArray();
        return new FeedbackPage(page, items.Count > take ? page[^1].Id : null);
    }

    /// <summary>A package's feedback, open first then newest: all of it for its publishers, the caller's own for anyone else.</summary>
    public async Task<FeedbackView[]> ListAsync(MarketplaceIdentity identity, string ns, string packageId, CancellationToken cancellationToken)
    {
        var (package, _) = await access.VisiblePackageAsync(identity, ns, packageId, cancellationToken);
        var query = db.Feedback.AsNoTracking().Include(item => item.SubmittedBy).Where(item => item.PackageId == package.Id);
        if (!identity.Owns(ns))
        {
            var userId = identity.UserId ?? -1;
            query = query.Where(item => item.SubmittedByUserId == userId);
        }

        var items = await query.OrderBy(item => item.Status).ThenByDescending(item => item.CreatedAt).Take(500).ToListAsync(cancellationToken);
        return items.Select(item => View(item, package.CanonicalId)).ToArray();
    }

    /// <summary>A package's publishers resolve or reopen feedback; the person who sent it hears when it is resolved.</summary>
    public async Task<FeedbackView> SetStatusAsync(MarketplaceIdentity identity, long id, FeedbackStatusRequest request, CancellationToken cancellationToken)
    {
        var status = request.Status?.Trim().ToLowerInvariant() switch
        {
            "open" => FeedbackStatus.Open,
            "resolved" => FeedbackStatus.Resolved,
            var other => throw new ProblemException(422, $"Feedback is open or resolved, not {other ?? "nothing"}."),
        };
        var feedback = await db.Feedback.Include(item => item.Package).Include(item => item.SubmittedBy).SingleOrDefaultAsync(item => item.Id == id, cancellationToken);
        if (feedback is null || !identity.Insider(feedback.Package.Namespace))
        {
            throw ProblemException.NotFound($"Feedback {id}");
        }

        if (!identity.Owns(feedback.Package.Namespace))
        {
            throw new ProblemException(403, "Only the package's publishers resolve its feedback.");
        }

        if (feedback.Status != status)
        {
            var now = timeProvider.GetUtcNow().UtcDateTime;
            feedback.Status = status;
            feedback.ResolvedAt = status == FeedbackStatus.Resolved ? now : null;
            feedback.ResolvedBy = status == FeedbackStatus.Resolved ? identity.Account : null;
            db.Audit(identity.Account, status == FeedbackStatus.Resolved ? "feedback.resolve" : "feedback.reopen", feedback.Package.CanonicalId, id.ToString(System.Globalization.CultureInfo.InvariantCulture), now);
            if (status == FeedbackStatus.Resolved)
            {
                notifications.Notify([feedback.SubmittedByUserId], identity.UserId, "feedback.resolved", $"Your feedback on {feedback.Package.Name} was resolved.", $"/p/{feedback.Package.CanonicalId}#feedback");
            }

            await db.SaveChangesAsync(cancellationToken);
        }

        return View(feedback, feedback.Package.CanonicalId);
    }

    private static FeedbackView View(Data.Feedback item, string packageId) =>
        new(
            item.Id,
            packageId,
            item.Kind.ToString().ToLowerInvariant(),
            item.Text,
            JsonNode.Parse(item.ContextJson) as JsonObject ?? [],
            item.Status.ToString().ToLowerInvariant(),
            item.SubmittedBy.Account,
            item.SubmittedBy.DisplayName,
            item.CreatedAt,
            item.ResolvedAt,
            item.ResolvedBy);

    /// <summary>Only the documented context fields, as short scalars: a client can't smuggle logs or arguments in.</summary>
    private static JsonObject Context(JsonObject? context)
    {
        var kept = new JsonObject();
        foreach (var field in ContextFields)
        {
            if (field == "mcpTest")
            {
                if (context?[field] is JsonObject test)
                {
                    var summary = new JsonObject();
                    foreach (var key in McpTestFields)
                    {
                        if (Scalar(test[key]) is { } value)
                        {
                            summary[key] = value;
                        }
                    }

                    kept[field] = summary;
                }

                continue;
            }

            if (Scalar(context?[field]) is { } scalar)
            {
                kept[field] = scalar;
            }
        }

        return kept;
    }

    private static JsonNode? Scalar(JsonNode? node) => node switch
    {
        JsonValue value when value.GetValueKind() is JsonValueKind.True or JsonValueKind.False or JsonValueKind.Number => value.DeepClone(),
        JsonValue value when value.GetValueKind() == JsonValueKind.String && value.GetValue<string>() is { Length: <= 128 } text => JsonValue.Create(text),
        _ => null,
    };
}
