namespace Marketplace.Api.Data;

/// <summary>
/// A person, keyed by one canonical account key (<see cref="Auth.AccountKey"/>) whatever spelling they signed in
/// with. A row also stands for someone named in a team or share list before they ever signed in
/// (<see cref="LastSeenAt"/> null); their first sign-in adopts it.
/// </summary>
public sealed class User
{
    public int Id { get; set; }

    /// <summary><c>corp\jane</c> for <c>CORP\jane</c> and <c>jane@corp.contoso.com</c>; a bare <c>jane</c> until a sign-in adopts it.</summary>
    public required string Key { get; set; }

    /// <summary>The account as last seen (or as first named).</summary>
    public required string Account { get; set; }

    public required string DisplayName { get; set; }

    /// <summary>The personal namespace, provisioned on first sign-in.</summary>
    public string? Namespace { get; set; }

    public DateTime CreatedAt { get; set; }

    public DateTime? LastSeenAt { get; set; }
}

/// <summary>
/// A namespace: <c>official</c>, a team's, or a person's. A personal namespace has its owner in
/// <see cref="OwnerUserId"/>; a team's owners are its <see cref="TeamMember"/> rows.
/// </summary>
public sealed class Publisher
{
    public required string Namespace { get; set; }

    public required string DisplayName { get; set; }

    public PublisherKind Kind { get; set; }

    public int? OwnerUserId { get; set; }

    public User? Owner { get; set; }

    public DateTime FirstSeenAt { get; set; }

    public DateTime LastPublishedAt { get; set; }

    /// <summary>The bundle a team pins for its members, surfaced first in the clients.</summary>
    public string? StarterKitNamespace { get; set; }

    public string? StarterKitBundleId { get; set; }
}

public enum PublisherKind
{
    Personal,
    Team,
    Official,
}

/// <summary>What a team member may do. Owners also manage the team; publishers publish; members see and install.</summary>
public enum TeamRole
{
    Member,
    Publisher,
    Owner,
}

public sealed class TeamMember
{
    public required string Namespace { get; set; }

    public int UserId { get; set; }

    public User User { get; set; } = null!;

    public TeamRole Role { get; set; }

    public DateTime JoinedAt { get; set; }
}

/// <summary>Everyone in an AD or Entra group (its CN, compared without case) holds <see cref="Role"/> in the team.</summary>
public sealed class TeamGroupBinding
{
    public required string Namespace { get; set; }

    public required string Group { get; set; }

    public TeamRole Role { get; set; }

    public required string AddedBy { get; set; }

    public DateTime AddedAt { get; set; }
}

/// <summary>A CI identity signed in with OIDC (<c>github:org/repo</c>, <c>app:&lt;oid&gt;</c>) that may publish to a namespace.</summary>
public sealed class NamespacePublisher
{
    public required string Namespace { get; set; }

    public required string Subject { get; set; }

    public required string AddedBy { get; set; }

    public DateTime AddedAt { get; set; }
}

public enum TokenScope
{
    Publish,
    Read,
}

/// <summary>
/// A scoped token for CI (<c>ap_pub_…</c>) or a container (<c>ap_read_…</c>). Only its SHA-256 is stored; the
/// secret is shown once. A read token may be narrowed to one bundle.
/// </summary>
public sealed class ApiToken
{
    public int Id { get; set; }

    public required string Name { get; set; }

    /// <summary><c>ap_pub_</c> or <c>ap_read_</c> plus the secret's first four characters, to tell tokens apart.</summary>
    public required string Prefix { get; set; }

    public required string Hash { get; set; }

    public TokenScope Scope { get; set; }

    public required string Namespace { get; set; }

    public string? BundleNamespace { get; set; }

    public string? BundleId { get; set; }

    public int CreatedByUserId { get; set; }

    public User CreatedBy { get; set; } = null!;

    public DateTime CreatedAt { get; set; }

    public DateTime? ExpiresAt { get; set; }

    public DateTime? RevokedAt { get; set; }

    public DateTime? LastUsedAt { get; set; }
}

public sealed class Package
{
    public int Id { get; set; }

    public required string Namespace { get; set; }

    public required string PackageId { get; set; }

    public required string Name { get; set; }

    public required string Description { get; set; }

    public string[] Tags { get; set; } = [];

    public DateTime CreatedAt { get; set; }

    public DateTime UpdatedAt { get; set; }

    /// <summary>Pulled from every PC: it leaves the catalog, and clients uninstall it at their next sync.</summary>
    public DateTime? RevokedAt { get; set; }

    public string? RevokedBy { get; set; }

    /// <summary>An admin revoked it, so only an admin may restore it.</summary>
    public bool RevokedByAdmin { get; set; }

    /// <summary>Published from a Git repository by <c>publish-repo</c>: portal edits are refused until an owner detaches it.</summary>
    public bool ManagedByGit { get; set; }

    /// <summary>Still installable, hidden from default search, with an optional replacement.</summary>
    public DateTime? DeprecatedAt { get; set; }

    public string? DeprecatedReplacedBy { get; set; }

    public string? DeprecationMessage { get; set; }

    public List<PackageVersion> Versions { get; set; } = [];

    public string CanonicalId => $"{Namespace}/{PackageId}";
}

/// <summary>Whether a version's MCP servers may reach audiences that need an admin's review.</summary>
public enum McpApproval
{
    NotRequired,
    Pending,
    Approved,
    Rejected,
}

public sealed class PackageVersion
{
    public int Id { get; set; }

    public int PackageId { get; set; }

    public Package Package { get; set; } = null!;

    public required string Version { get; set; }

    /// <summary>Path inside the artifact store, relative to the configured prefix; <c>….alt.zip</c> when the plain path was taken.</summary>
    public required string StoragePath { get; set; }

    public required string ArchiveDigest { get; set; }

    public long SizeBytes { get; set; }

    /// <summary>The uploaded package's manifest entry, as JSON, with unprefixed component paths.</summary>
    public required string ManifestJson { get; set; }

    public string[] ComponentKinds { get; set; } = [];

    public string[] Tags { get; set; } = [];

    public required string PublishedBy { get; set; }

    public DateTime PublishedAt { get; set; }

    public string? Changelog { get; set; }

    public bool Yanked { get; set; }

    /// <summary>The version's MCP servers as a JSON array of <c>McpServerFacts</c>.</summary>
    public string? McpServersJson { get; set; }

    /// <summary>The version's skills as a JSON array of <c>SkillFacts</c>.</summary>
    public string? SkillsJson { get; set; }

    /// <summary>The first skill's SKILL.md, for the package page; read from the archive when first asked for.</summary>
    public string? Readme { get; set; }

    public McpApproval McpApproval { get; set; }

    public string? McpReviewedBy { get; set; }

    public DateTime? McpReviewedAt { get; set; }

    public string? McpReviewNote { get; set; }

    public string? SourceRepoUrl { get; set; }

    public string? SourceBranch { get; set; }

    public string? SourcePath { get; set; }

    public string? SourceCommit { get; set; }

    public bool ManagedByGit { get; set; }

    /// <summary>An admin deleted the stored archive (a leaked secret, say). The row stays so the number is never reused.</summary>
    public DateTime? PurgedAt { get; set; }

    public string? PurgedBy { get; set; }
}

public sealed class ClientEvent
{
    public long Id { get; set; }

    public int UserId { get; set; }

    public required string Kind { get; set; }

    public DateTime OccurredAt { get; set; }

    public required string ClientVersion { get; set; }

    /// <summary>The canonical id. Not a foreign key: installs of a package an admin deleted still tell PCs to remove it.</summary>
    public string? PackageId { get; set; }

    public string? Version { get; set; }

    public string? FromVersion { get; set; }

    public string[] Agents { get; set; } = [];

    public DateTime ReceivedAt { get; set; }
}

/// <summary>The latest heartbeat per person and PC. <see cref="Device"/> is empty for apps that do not send one.</summary>
public sealed class Heartbeat
{
    public int UserId { get; set; }

    public string Device { get; set; } = string.Empty;

    public DateTime OccurredAt { get; set; }

    public required string ClientVersion { get; set; }

    public required string OsBuild { get; set; }

    /// <summary><c>windows-vdi</c>, <c>wsl</c>, <c>linux-container</c>, <c>linux</c>, or <c>windows</c>; null from apps that do not say.</summary>
    public string? Environment { get; set; }

    public string[] Agents { get; set; } = [];

    public string[] Installed { get; set; } = [];

    /// <summary>Preflight check statuses as a JSON object of id to status.</summary>
    public required string ChecksJson { get; set; }

    /// <summary>The installed version of each package, as a JSON object of canonical id to version.</summary>
    public string InstalledVersionsJson { get; set; } = "{}";

    public DateTime ReceivedAt { get; set; }
}

/// <summary>
/// One day of an MCP server's tool calls from one subject (a person or a token) in one app and environment,
/// as <c>mcp-bridge</c> rolls them up. A resend of the same day replaces it. Never arguments or results.
/// </summary>
public sealed class McpUsage
{
    public DateOnly Day { get; set; }

    public required string Server { get; set; }

    public required string Tool { get; set; }

    public required string App { get; set; }

    public required string Environment { get; set; }

    /// <summary><c>user:&lt;id&gt;</c> or <c>token:&lt;id&gt;</c>, to count active users without naming them.</summary>
    public required string Subject { get; set; }

    public int Calls { get; set; }

    /// <summary>Error counts by kind (<c>auth_401</c>, <c>timeout</c>, …) as a JSON object.</summary>
    public string ErrorsJson { get; set; } = "{}";

    public int? P50Ms { get; set; }

    public int? P95Ms { get; set; }

    public DateTime ReceivedAt { get; set; }
}

/// <summary>
/// Who may see and install a namespace (<c>ns</c>), a package, or a bundle (<c>ns/id</c>). No row means
/// public for a namespace and <see cref="Visibility.Inherit"/> for anything in it. The share list is kept
/// whatever the visibility, so switching back to private restores it. People on it are <see cref="AccessRuleUser"/> rows.
/// </summary>
public sealed class AccessRule
{
    public required string Target { get; set; }

    public Visibility Visibility { get; set; }

    public string[] Teams { get; set; } = [];

    public string[] Groups { get; set; } = [];

    public required string UpdatedBy { get; set; }

    public DateTime UpdatedAt { get; set; }

    public List<AccessRuleUser> Users { get; set; } = [];
}

public sealed class AccessRuleUser
{
    public required string Target { get; set; }

    public int UserId { get; set; }

    public User User { get; set; } = null!;
}

/// <summary>A namespace is public or private; a package or bundle can also follow its namespace.</summary>
public enum Visibility
{
    Inherit,
    Public,
    Private,
}

/// <summary>A named list of live packages, from any namespace, installed together. It has no archive or versions.</summary>
public sealed class Bundle
{
    public required string Namespace { get; set; }

    public required string BundleId { get; set; }

    public required string Name { get; set; }

    public string Description { get; set; } = string.Empty;

    public string[] Members { get; set; } = [];

    /// <summary>Whoever may see the bundle may also install its members from the bundle's own namespace.</summary>
    public bool GrantTeamItems { get; set; }

    public required string UpdatedBy { get; set; }

    public DateTime CreatedAt { get; set; }

    public DateTime UpdatedAt { get; set; }

    public string CanonicalId => $"{Namespace}/{BundleId}";
}

/// <summary>A problem with a package, for the marketplace admins.</summary>
public sealed class PackageReport
{
    public long Id { get; set; }

    public int PackageId { get; set; }

    public Package Package { get; set; } = null!;

    public int ReporterUserId { get; set; }

    public User Reporter { get; set; } = null!;

    public required string Reason { get; set; }

    public DateTime CreatedAt { get; set; }

    public DateTime? ResolvedAt { get; set; }

    public string? ResolvedBy { get; set; }

    /// <summary>What whoever resolved it told the reporter.</summary>
    public string? Note { get; set; }
}

public enum FeedbackKind
{
    Bug,
    Improvement,
}

public enum FeedbackStatus
{
    Open,
    Resolved,
}

/// <summary>A bug report or improvement idea a person (or their agent) sent about a package, for its publishers.</summary>
public sealed class Feedback
{
    public long Id { get; set; }

    public int PackageId { get; set; }

    public Package Package { get; set; } = null!;

    public int SubmittedByUserId { get; set; }

    public User SubmittedBy { get; set; } = null!;

    public FeedbackKind Kind { get; set; }

    public required string Text { get; set; }

    /// <summary>Privacy-safe context the client attached: version, app, OS, client version, an MCP test summary.</summary>
    public string ContextJson { get; set; } = "{}";

    public FeedbackStatus Status { get; set; }

    public DateTime CreatedAt { get; set; }

    public DateTime? ResolvedAt { get; set; }

    public string? ResolvedBy { get; set; }
}

/// <summary>Something one person should hear about, shown in the portal and as a desktop notification.</summary>
public sealed class Notification
{
    public long Id { get; set; }

    public int UserId { get; set; }

    public required string Kind { get; set; }

    public required string Text { get; set; }

    /// <summary>A portal path such as <c>/p/ns/id</c>, or null.</summary>
    public string? Link { get; set; }

    public DateTime CreatedAt { get; set; }

    public DateTime? ReadAt { get; set; }
}

/// <summary>Who changed what: every mutation an owner or admin makes. Append-only.</summary>
public sealed class AuditEvent
{
    public long Id { get; set; }

    public DateTime At { get; set; }

    public required string Actor { get; set; }

    public required string Action { get; set; }

    public required string Target { get; set; }

    public string? Detail { get; set; }
}

/// <summary>A person an admin stopped from changing anything; their personal namespace is hidden.</summary>
public sealed class Block
{
    public int UserId { get; set; }

    public User User { get; set; } = null!;

    public required string BlockedBy { get; set; }

    public DateTime BlockedAt { get; set; }

    public string? Reason { get; set; }
}
