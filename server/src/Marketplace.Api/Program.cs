using System.Net;
using System.Text.Json;
using System.Text.Json.Serialization;
using System.Threading.RateLimiting;
using Marketplace.Api;
using Marketplace.Api.Access;
using Marketplace.Api.Auth;
using Marketplace.Api.Catalog;
using Marketplace.Api.Configuration;
using Marketplace.Api.Data;
using Marketplace.Api.Endpoints;
using Marketplace.Api.Events;
using Marketplace.Api.Notifications;
using Marketplace.Api.Packages;
using Marketplace.Api.Storage;
using Marketplace.Api.Teams;
using Microsoft.AspNetCore.Authentication;
using Microsoft.AspNetCore.Authentication.JwtBearer;
using Microsoft.AspNetCore.Authentication.Negotiate;
using Microsoft.AspNetCore.Http.Features;
using Microsoft.AspNetCore.HttpOverrides;
using Microsoft.AspNetCore.ResponseCompression;
using Microsoft.EntityFrameworkCore;

var builder = WebApplication.CreateBuilder(args);

builder.Services.Configure<ServerOptions>(builder.Configuration.GetSection(ServerOptions.Section));
builder.Services.Configure<ArtifactKeeperOptions>(builder.Configuration.GetSection(ArtifactKeeperOptions.Section));
builder.Services.Configure<AuthOptions>(builder.Configuration.GetSection(AuthOptions.Section));
builder.Services.Configure<ClientOptions>(builder.Configuration.GetSection(ClientOptions.Section));
builder.Services.Configure<ValidatorOptions>(builder.Configuration.GetSection(ValidatorOptions.Section));
builder.Services.Configure<DatabaseOptions>(builder.Configuration.GetSection(DatabaseOptions.Section));
builder.Services.Configure<NotificationOptions>(builder.Configuration.GetSection(NotificationOptions.Section));
builder.Services.Configure<McpOptions>(builder.Configuration.GetSection(McpOptions.Section));
builder.Services.Configure<CatalogOptions>(builder.Configuration.GetSection(CatalogOptions.Section));
builder.Services.Configure<MetricsOptions>(builder.Configuration.GetSection(MetricsOptions.Section));
builder.Services.Configure<FormOptions>(options =>
{
    // At least the publish endpoint's request limit, so an oversized upload gets its 413 rather than a form-reading 400.
    options.MultipartBodyLengthLimit = MarketplaceEndpoints.MaxUploadRequestBytes;
    // A browser upload sends a file and a path value per file, plus a few fields.
    options.ValueCountLimit = 2 * PublishService.MaxUploadFiles + 16;
});
var serverOptions = builder.Configuration.GetSection(ServerOptions.Section).Get<ServerOptions>() ?? new ServerOptions();
builder.Services.Configure<ForwardedHeadersOptions>(options =>
{
    options.ForwardedHeaders = ForwardedHeaders.XForwardedFor | ForwardedHeaders.XForwardedProto;
    options.KnownIPNetworks.Clear();
    options.KnownProxies.Clear();
    foreach (var proxy in serverOptions.TrustedProxies)
    {
        if (proxy.Contains('/'))
        {
            options.KnownIPNetworks.Add(System.Net.IPNetwork.Parse(proxy));
        }
        else
        {
            options.KnownProxies.Add(IPAddress.Parse(proxy));
        }
    }
});

var authOptions = builder.Configuration.GetSection(AuthOptions.Section).Get<AuthOptions>() ?? new AuthOptions();
var devHeader = builder.Environment.IsDevelopment() || authOptions.AllowDevHeader;
var schemes = new List<string>();
if (authOptions.EnableNegotiate)
{
    schemes.Add(NegotiateDefaults.AuthenticationScheme);
}

if (devHeader)
{
    schemes.Add(DevHeaderAuthenticationHandler.SchemeName);
}

if (authOptions.Machines.Length > 0)
{
    schemes.Add(JwtBearerDefaults.AuthenticationScheme);
}

if (schemes.Count == 0)
{
    throw new InvalidOperationException("No authentication scheme is enabled: set Auth:EnableNegotiate or run in Development.");
}

// Team owners' scoped tokens work beside whichever sign-in the deployment uses.
schemes.Add(ApiTokenAuthentication.SchemeName);

const string forwardingScheme = "Marketplace";
var authentication = builder.Services.AddAuthentication(options =>
{
    options.DefaultScheme = forwardingScheme;
    options.DefaultChallengeScheme = forwardingScheme;
});
authentication.AddPolicyScheme(forwardingScheme, forwardingScheme, options =>
{
    options.ForwardDefaultSelector = context =>
        (ApiTokenAuthentication.Carries(context) ? ApiTokenAuthentication.SchemeName : null)
        ?? MachineAuthentication.SelectScheme(context, authOptions.Machines)
        ?? (devHeader && (!authOptions.EnableNegotiate || context.Request.Headers.ContainsKey(DevHeaderAuthenticationHandler.UserHeader))
            ? DevHeaderAuthenticationHandler.SchemeName
            : NegotiateDefaults.AuthenticationScheme);
});
authentication.AddMachines(authOptions.Machines);
authentication.AddScheme<AuthenticationSchemeOptions, ApiTokenAuthentication>(ApiTokenAuthentication.SchemeName, null);
if (authOptions.EnableNegotiate)
{
    authentication.AddNegotiate(options =>
    {
        if (authOptions.LdapDomain is { Length: > 0 } domain)
        {
            options.EnableLdap(settings =>
            {
                settings.Domain = domain;
                settings.MachineAccountName = authOptions.LdapMachineAccountName;
                settings.MachineAccountPassword = authOptions.LdapMachineAccountPassword;
            });
        }
    });
}

if (devHeader)
{
    authentication.AddScheme<AuthenticationSchemeOptions, DevHeaderAuthenticationHandler>(DevHeaderAuthenticationHandler.SchemeName, null);
}

builder.Services.AddAuthorization(options =>
{
    options.AddPolicy(MarketplaceEndpoints.AdminPolicy, policy => policy
        .RequireAuthenticatedUser()
        // Every requirement runs even when the caller is anonymous, and an anonymous principal has no name to resolve.
        .RequireAssertion(context => context.User.Identity?.IsAuthenticated == true && IdentityResolver.IsAdmin(context.User, authOptions)));
});

builder.Services.AddDbContext<MarketplaceDbContext>(options =>
    options.UseNpgsql(builder.Configuration.GetConnectionString("Marketplace")));
builder.Services.AddSingleton(TimeProvider.System);
builder.Services.AddMemoryCache();
builder.Services.AddHttpClient<ArtifactKeeperStore>((services, client) =>
{
    var options = builder.Configuration.GetSection(ArtifactKeeperOptions.Section).Get<ArtifactKeeperOptions>() ?? new ArtifactKeeperOptions();
    client.BaseAddress = new Uri(options.BaseUrl.TrimEnd('/') + "/");
    client.Timeout = TimeSpan.FromSeconds(120);
}).ConfigurePrimaryHttpMessageHandler(() => new SocketsHttpHandler
{
    // The store is a singleton holding one client, so connections must re-resolve DNS when Artifact Keeper moves.
    PooledConnectionLifetime = TimeSpan.FromMinutes(2),
});
builder.Services.AddSingleton<IArtifactStore>(services => services.GetRequiredService<ArtifactKeeperStore>());
builder.Services.AddSingleton<IPackageValidator, ProcessPackageValidator>();
builder.Services.AddHttpClient(NotificationService.WebhookClient, client => client.Timeout = TimeSpan.FromSeconds(10));
builder.Services.AddScoped<UserDirectory>();
builder.Services.AddScoped<TokenService>();
builder.Services.AddScoped<FeedbackService>();
builder.Services.AddScoped<CoworkExporter>();
builder.Services.AddScoped<NotificationService>();
builder.Services.AddScoped<PublishService>();
builder.Services.AddScoped<CatalogService>();
builder.Services.AddScoped<AccessService>();
builder.Services.AddScoped<EventsService>();
builder.Services.AddScoped<TeamService>();
builder.Services.AddScoped<BundleService>();
builder.Services.AddScoped<RepositoryPublishService>();
builder.Services.AddProblemDetails();
builder.Services.AddExceptionHandler<ProblemExceptionHandler>();
// Malformed bodies and route values throw so ProblemExceptionHandler can say what was wrong, in every environment.
builder.Services.Configure<RouteHandlerOptions>(options => options.ThrowOnBadRequest = true);
builder.Services.ConfigureHttpJsonOptions(options => options.SerializerOptions.Converters.Add(new JsonStringEnumConverter(JsonNamingPolicy.CamelCase)));
builder.Services.AddOpenApi();
builder.Services.AddResponseCompression(options =>
{
    options.EnableForHttps = true;
    options.Providers.Add<BrotliCompressionProvider>();
    options.Providers.Add<GzipCompressionProvider>();
});

// Writes are limited per account: uploads by the hour, everything else by the minute. Reads never are.
var limits = builder.Configuration.GetSection(RateLimitOptions.Section).Get<RateLimitOptions>() ?? new RateLimitOptions();
builder.Services.AddRateLimiter(options =>
{
    options.GlobalLimiter = PartitionedRateLimiter.Create<HttpContext, string>(context =>
    {
        var request = context.Request;
        if (HttpMethods.IsGet(request.Method) || HttpMethods.IsHead(request.Method) || context.User.Identity?.Name is not { Length: > 0 } account)
        {
            return RateLimitPartition.GetNoLimiter(string.Empty);
        }

        var path = request.Path.Value ?? string.Empty;
        var upload = HttpMethods.IsPost(request.Method) && (path.EndsWith("/versions", StringComparison.Ordinal) || path.EndsWith("/publish-repo", StringComparison.Ordinal));
        return upload
            ? RateLimitPartition.GetFixedWindowLimiter("upload:" + account.ToLowerInvariant(), _ => new FixedWindowRateLimiterOptions { PermitLimit = limits.UploadsPerHour, Window = TimeSpan.FromHours(1) })
            : RateLimitPartition.GetFixedWindowLimiter("write:" + account.ToLowerInvariant(), _ => new FixedWindowRateLimiterOptions { PermitLimit = limits.WritesPerMinute, Window = TimeSpan.FromMinutes(1) });
    });
    options.OnRejected = async (context, cancellationToken) =>
    {
        var wait = context.Lease.TryGetMetadata(MetadataName.RetryAfter, out var retryAfter) ? (int)Math.Ceiling(retryAfter.TotalSeconds) : 60;
        context.HttpContext.Response.StatusCode = StatusCodes.Status429TooManyRequests;
        context.HttpContext.Response.Headers.RetryAfter = wait.ToString(System.Globalization.CultureInfo.InvariantCulture);
        await context.HttpContext.RequestServices.GetRequiredService<IProblemDetailsService>().WriteAsync(new ProblemDetailsContext
        {
            HttpContext = context.HttpContext,
            ProblemDetails = new Microsoft.AspNetCore.Mvc.ProblemDetails { Status = 429, Title = $"Too many changes in a short time. Wait {wait} seconds and try again." },
        });
    };
});

var app = builder.Build();

if (devHeader && authOptions.EnableNegotiate && !app.Environment.IsDevelopment())
{
    app.Logger.LogWarning("Auth:AllowDevHeader is on beside Negotiate outside Development: anyone who can reach this server can claim any account with X-Dev-User. Use this only on a network without a domain.");
}

if (serverOptions.TrustedProxies.Length == 0 && !app.Environment.IsDevelopment())
{
    app.Logger.LogWarning("Server:TrustedProxies is empty, so X-Forwarded-For and X-Forwarded-Proto are trusted from anyone who can reach this server. List the reverse proxy.");
}

app.UseForwardedHeaders();
app.UseExceptionHandler();
app.UseStatusCodePages();
app.UsePortalFiles(serverOptions);
app.UseAuthentication();
app.UseRateLimiter();

// Only the two large, secret-free documents every client fetches are compressed (no BREACH exposure elsewhere).
app.UseWhen(context => context.Request.Path.StartsWithSegments("/api/v2/catalog") || context.Request.Path.StartsWithSegments("/metrics"), branch => branch.UseResponseCompression());
app.UseAuthorization();
app.MapOpenApi().AllowAnonymous();
app.MapMarketplace(schemes);
app.MapPortalFallback();

var databaseOptions = app.Configuration.GetSection(DatabaseOptions.Section).Get<DatabaseOptions>() ?? new DatabaseOptions();
if (databaseOptions.MigrateOnStartup)
{
    using var scope = app.Services.CreateScope();
    await scope.ServiceProvider.GetRequiredService<MarketplaceDbContext>().Database.MigrateAsync();
}

app.Run();

/// <summary>Exposes the entry point to the integration tests.</summary>
public partial class Program;
