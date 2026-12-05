namespace Marketplace.Api.Configuration;

/// <summary>Where clients reach this server. Used to build catalog URLs.</summary>
public sealed class ServerOptions
{
    public const string Section = "Server";

    /// <summary>Public HTTPS base URL, for example <c>https://marketplace.ragsdale.dev</c>.</summary>
    public string PublicBaseUrl { get; set; } = "https://localhost:8080";

    public string CatalogId { get; set; } = "marketplace";

    public string CatalogName { get; set; } = "Marketplace";

    public string CatalogDescription { get; set; } = "Skills and MCP servers published by people at the company.";

    /// <summary>Folder served at <c>/downloads</c>: the installer <c>manifest.json</c> and <c>releases/</c>. Unset serves nothing.</summary>
    public string? DownloadsPath { get; set; }

    /// <summary>
    /// Folder baked into the server image that holds the headless CLI builds, served at <c>/downloads</c> after
    /// <see cref="DownloadsPath"/> (so a mounted downloads volume never hides them): <c>linux-x64/agent-plugins</c>
    /// is the static Linux CLI that containers, sandbox VMs, CI runners, and WSL install with one <c>curl</c>.
    /// </summary>
    public string? CliDownloadsPath { get; set; }

    /// <summary>
    /// Reverse proxies whose <c>X-Forwarded-For</c> and <c>X-Forwarded-Proto</c> are trusted: IP addresses or CIDR
    /// ranges. Empty trusts any sender, which is only safe when nothing but the proxy can reach the server.
    /// </summary>
    public string[] TrustedProxies { get; set; } = [];
}

public sealed class ArtifactKeeperOptions
{
    public const string Section = "ArtifactKeeper";

    public string BaseUrl { get; set; } = "http://artifact-keeper:8080";

    public string Repository { get; set; } = "files";

    public string Prefix { get; set; } = "marketplace";

    public string Username { get; set; } = string.Empty;

    public string Password { get; set; } = string.Empty;
}

public sealed class AuthOptions
{
    public const string Section = "Auth";

    /// <summary>
    /// Registers the Negotiate (Kerberos) scheme. Always on in a real deployment; the integration
    /// tests turn it off because the handler requires Kestrel's connection features.
    /// </summary>
    public bool EnableNegotiate { get; set; } = true;

    /// <summary>Enables LDAP group claims for Negotiate on Linux. Optional.</summary>
    public string? LdapDomain { get; set; }

    /// <summary>
    /// The account LDAP lookups bind as, with <see cref="LdapMachineAccountPassword"/>. Unset binds with the
    /// Kerberos client credentials in <c>KRB5_CLIENT_KTNAME</c> or the ticket cache.
    /// </summary>
    public string? LdapMachineAccountName { get; set; }

    public string? LdapMachineAccountPassword { get; set; }

    /// <summary>Accounts (<c>DOMAIN\user</c> or <c>user</c>) that may call <c>/api/admin/*</c>.</summary>
    public string[] AdminAccounts { get; set; } = [];

    /// <summary>A group or role claim value that grants admin.</summary>
    public string? AdminGroup { get; set; }

    /// <summary>Accounts that may publish under the <c>official</c> namespace.</summary>
    public string[] OfficialPublishers { get; set; } = [];

    /// <summary>
    /// Trust <c>X-Dev-User</c>. Always on in Development. Outside Development it lets anyone claim any
    /// account, so it is only for a server without a domain (the home lab); startup logs a warning.
    /// </summary>
    public bool AllowDevHeader { get; set; }

    /// <summary>
    /// Token issuers whose app-only tokens sign in CI pipelines. Each becomes a JwtBearer scheme; the
    /// caller's account is <see cref="MachineIssuer.Prefix"/> plus the value of <see cref="MachineIssuer.AccountClaim"/>.
    /// </summary>
    public MachineIssuer[] Machines { get; set; } = [];
}

/// <summary>An OIDC issuer CI pipelines sign in with, such as Entra ID or GitHub Actions.</summary>
public sealed class MachineIssuer
{
    /// <summary>The issuer, whose <c>/.well-known/openid-configuration</c> names its signing keys.</summary>
    public string Authority { get; set; } = string.Empty;

    /// <summary>The audience tokens must be minted for: the marketplace's app ID URI, or the URL GitHub is asked for.</summary>
    public string Audience { get; set; } = string.Empty;

    /// <summary>The claim that names the pipeline: <c>oid</c> on Entra ID, <c>repository</c> on GitHub.</summary>
    public string AccountClaim { get; set; } = string.Empty;

    /// <summary>Put before the claim value, such as <c>app:</c> or <c>github:</c>, so a machine never looks like a person.</summary>
    public string Prefix { get; set; } = string.Empty;
}

public sealed class ClientOptions
{
    public const string Section = "Client";

    /// <summary>Older desktop apps and CLIs get 426 from everything but <c>/api/v2/me</c> and <c>/api/v2/events</c>.</summary>
    public string MinimumVersion { get; set; } = "2.0.0";

    public string LatestVersion { get; set; } = "2.0.0";
}

/// <summary>How MCP servers are tiered and approved (<c>Mcp</c> section).</summary>
public sealed class McpOptions
{
    public const string Section = "Mcp";

    /// <summary>
    /// Host suffix patterns of internal remote MCP servers, such as <c>*.contoso.internal</c> (any subdomain) or
    /// <c>mcp.contoso.internal</c> (that host). A remote server elsewhere is external.
    /// </summary>
    public string[] AllowedRemoteDomains { get; set; } = [];

    /// <summary>A version whose servers are all internal remote ones needs no admin review.</summary>
    public bool AutoApproveInternalRemote { get; set; } = true;
}

/// <summary>What the V2 catalog adds beyond packages and bundles (<c>Catalog</c> section).</summary>
public sealed class CatalogOptions
{
    public const string Section = "Catalog";

    /// <summary>The bundle clients offer on first launch, when it exists and the caller may see it.</summary>
    public string OnboardingBundle { get; set; } = "official/onboarding";
}

/// <summary>The Prometheus endpoint at <c>/metrics</c> (<c>Metrics</c> section).</summary>
public sealed class MetricsOptions
{
    public const string Section = "Metrics";

    /// <summary>When set, a scrape must send <c>Authorization: Bearer</c> with it; unset leaves <c>/metrics</c> open.</summary>
    public string? BearerToken { get; set; }
}

/// <summary>Where new MCP reviews and problem reports are announced besides the admin portal.</summary>
public sealed class NotificationOptions
{
    public const string Section = "Notifications";

    /// <summary>Receives <c>POST { text, link }</c>, for example a Teams or Slack incoming webhook. Unset sends nothing.</summary>
    public string? WebhookUrl { get; set; }
}

/// <summary>Per-account limits on changes; reads are never limited.</summary>
public sealed class RateLimitOptions
{
    public const string Section = "RateLimits";

    public int WritesPerMinute { get; set; } = 120;

    /// <summary>Publishes, which store an archive each.</summary>
    public int UploadsPerHour { get; set; } = 60;
}

public sealed class ValidatorOptions
{
    public const string Section = "Validator";

    /// <summary>Path to the Rust <c>validate-source</c> binary.</summary>
    public string Path { get; set; } = "validate-source";

    public int TimeoutSeconds { get; set; } = 60;
}

public sealed class DatabaseOptions
{
    public const string Section = "Database";

    public bool MigrateOnStartup { get; set; } = true;
}
