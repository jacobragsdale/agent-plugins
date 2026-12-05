using Marketplace.Api.Auth;
using Marketplace.Api.Configuration;
using Marketplace.Api.Data;
using Microsoft.EntityFrameworkCore;
using Microsoft.Extensions.Options;

namespace Marketplace.Api.Notifications;

public sealed record NotificationView(long Id, string Kind, string Text, string? Link, DateTime CreatedAt, bool Read);

public sealed record NotificationsView(NotificationView[] Items);

/// <summary>Marks the caller's notifications from <see cref="From"/> to <see cref="UpTo"/> read; either end open when left out.</summary>
public sealed record ReadRequest(long? UpTo, long? From = null);

/// <summary>
/// What people hear about: review decisions, feedback, being added to a team or a share list, and an admin pulling
/// their package. The portal lists them and the desktop app shows new ones.
/// </summary>
public sealed class NotificationService(
    MarketplaceDbContext db,
    IOptions<AuthOptions> auth,
    IOptions<ServerOptions> server,
    IOptions<NotificationOptions> options,
    IHttpClientFactory httpClients,
    TimeProvider timeProvider,
    ILogger<NotificationService> logger)
{
    public const int MaxLimit = 200;
    public const string WebhookClient = "webhook";

    /// <summary>Queues one notification per recipient, never to <paramref name="actor"/>; saved with the caller's next <c>SaveChanges</c>.</summary>
    public void Notify(IEnumerable<int> recipients, int? actor, string kind, string text, string? link)
    {
        var now = timeProvider.GetUtcNow().UtcDateTime;
        foreach (var user in recipients.Distinct().Where(user => user != actor))
        {
            db.Notifications.Add(new Notification
            {
                UserId = user,
                Kind = kind,
                Text = text.Length <= 512 ? text : text[..509] + "...",
                Link = link,
                CreatedAt = now,
            });
        }
    }

    /// <summary>
    /// Who publishes in a namespace: a person's own, a team's owners and publishers, or for <c>official</c> the
    /// signed-in people its configured admins and publishers name.
    /// </summary>
    public async Task<int[]> OwnersAsync(string ns, CancellationToken cancellationToken)
    {
        if (ns == MarketplaceIdentity.OfficialNamespace)
        {
            var entries = auth.Value.AdminAccounts.Concat(auth.Value.OfficialPublishers).ToArray();
            var ids = new List<int>();
            foreach (var name in entries.Select(AccountKey.Username).Select(name => name.ToLowerInvariant()).Distinct())
            {
                var suffix = "\\" + name;
                var candidates = await db.Users.AsNoTracking()
                    .Where(user => user.Key == name || user.Key.EndsWith(suffix))
                    .Select(user => new { user.Id, user.Key })
                    .ToListAsync(cancellationToken);
                ids.AddRange(candidates.Where(user => entries.Any(entry => AccountKey.Matches(entry, user.Key))).Select(user => user.Id));
            }

            return ids.Distinct().ToArray();
        }

        var publisher = await db.Publishers.AsNoTracking().SingleOrDefaultAsync(candidate => candidate.Namespace == ns, cancellationToken);
        return publisher?.Kind == PublisherKind.Team
            ? await db.TeamMembers.AsNoTracking().Where(member => member.Namespace == ns && member.Role != TeamRole.Member).Select(member => member.UserId).ToArrayAsync(cancellationToken)
            : publisher?.OwnerUserId is { } owner ? [owner] : [];
    }

    public async Task<NotificationsView> ListAsync(MarketplaceIdentity identity, long? after, long? before, int? limit, CancellationToken cancellationToken)
    {
        var take = Math.Clamp(limit ?? 50, 1, MaxLimit);
        var query = Mine(identity);
        var items = after is { } since
            ? query.Where(notification => notification.Id > since).OrderBy(notification => notification.Id)
            : query.Where(notification => before == null || notification.Id < before).OrderByDescending(notification => notification.Id);
        return new NotificationsView(await items.Take(take)
            .Select(notification => new NotificationView(notification.Id, notification.Kind, notification.Text, notification.Link, notification.CreatedAt, notification.ReadAt != null))
            .ToArrayAsync(cancellationToken));
    }

    public async Task ReadAsync(MarketplaceIdentity identity, long from, long upTo, CancellationToken cancellationToken)
    {
        var now = timeProvider.GetUtcNow().UtcDateTime;
        await Mine(identity)
            .Where(notification => notification.Id >= from && notification.Id <= upTo && notification.ReadAt == null)
            .ExecuteUpdateAsync(setters => setters.SetProperty(notification => notification.ReadAt, now), cancellationToken);
    }

    public async Task<int> UnreadAsync(MarketplaceIdentity identity, CancellationToken cancellationToken) =>
        await Mine(identity).CountAsync(notification => notification.ReadAt == null, cancellationToken);

    /// <summary>
    /// Posts <c>{ text, link }</c> to <c>Notifications:WebhookUrl</c>, when set, without holding up the request.
    /// A failure is logged; the admin portal still has everything.
    /// </summary>
    public void Webhook(string text, string? link)
    {
        if (options.Value.WebhookUrl is not { Length: > 0 } url)
        {
            return;
        }

        var body = new { text, link = link is null ? null : server.Value.PublicBaseUrl.TrimEnd('/') + link };
        var client = httpClients.CreateClient(WebhookClient);
        _ = Task.Run(async () =>
        {
            try
            {
                using var response = await client.PostAsJsonAsync(url, body);
                response.EnsureSuccessStatusCode();
            }
            catch (Exception error) when (error is HttpRequestException or TaskCanceledException)
            {
                logger.LogWarning(error, "The notification webhook failed.");
            }
        });
    }

    private IQueryable<Notification> Mine(MarketplaceIdentity identity) =>
        identity.UserId is { } user ? db.Notifications.Where(notification => notification.UserId == user) : db.Notifications.Where(_ => false);
}
