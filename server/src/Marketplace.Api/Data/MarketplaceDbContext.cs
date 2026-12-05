using Microsoft.EntityFrameworkCore;

namespace Marketplace.Api.Data;

public sealed class MarketplaceDbContext(DbContextOptions<MarketplaceDbContext> options) : DbContext(options)
{
    public DbSet<User> Users => Set<User>();

    public DbSet<Publisher> Publishers => Set<Publisher>();

    public DbSet<TeamMember> TeamMembers => Set<TeamMember>();

    public DbSet<TeamGroupBinding> TeamGroupBindings => Set<TeamGroupBinding>();

    public DbSet<NamespacePublisher> NamespacePublishers => Set<NamespacePublisher>();

    public DbSet<ApiToken> ApiTokens => Set<ApiToken>();

    public DbSet<Package> Packages => Set<Package>();

    public DbSet<PackageVersion> PackageVersions => Set<PackageVersion>();

    public DbSet<ClientEvent> Events => Set<ClientEvent>();

    public DbSet<Heartbeat> Heartbeats => Set<Heartbeat>();

    public DbSet<McpUsage> McpUsage => Set<McpUsage>();

    public DbSet<PackageReport> Reports => Set<PackageReport>();

    public DbSet<Feedback> Feedback => Set<Feedback>();

    public DbSet<AccessRule> AccessRules => Set<AccessRule>();

    public DbSet<AccessRuleUser> AccessRuleUsers => Set<AccessRuleUser>();

    public DbSet<Bundle> Bundles => Set<Bundle>();

    public DbSet<Notification> Notifications => Set<Notification>();

    public DbSet<AuditEvent> AuditEvents => Set<AuditEvent>();

    public DbSet<Block> Blocks => Set<Block>();

    /// <summary>Records who changed what; saved with the caller's next <c>SaveChanges</c>.</summary>
    public void Audit(string actor, string action, string target, string? detail, DateTime at) =>
        AuditEvents.Add(new AuditEvent
        {
            At = at,
            Actor = actor,
            Action = action,
            Target = target.Length <= 256 ? target : target[..256],
            Detail = detail is null || detail.Length <= 1024 ? detail : detail[..1024],
        });

    /// <summary>Serializes writes to one namespace until the surrounding transaction ends.</summary>
    public async Task LockNamespaceAsync(string ns, CancellationToken cancellationToken) =>
        await Database.ExecuteSqlAsync($"SELECT pg_advisory_xact_lock(hashtext({ns}))", cancellationToken);

    protected override void OnModelCreating(ModelBuilder modelBuilder)
    {
        modelBuilder.Entity<User>(entity =>
        {
            entity.Property(user => user.Key).HasMaxLength(256);
            entity.Property(user => user.Account).HasMaxLength(256);
            entity.Property(user => user.DisplayName).HasMaxLength(120);
            entity.Property(user => user.Namespace).HasMaxLength(16);
            entity.HasIndex(user => user.Key).IsUnique();
            entity.HasIndex(user => user.Namespace).IsUnique();
        });

        modelBuilder.Entity<Publisher>(entity =>
        {
            entity.HasKey(publisher => publisher.Namespace);
            entity.Property(publisher => publisher.Namespace).HasMaxLength(16);
            entity.Property(publisher => publisher.DisplayName).HasMaxLength(120);
            entity.Property(publisher => publisher.Kind).HasConversion<string>().HasMaxLength(16);
            entity.Property(publisher => publisher.StarterKitNamespace).HasMaxLength(16);
            entity.Property(publisher => publisher.StarterKitBundleId).HasMaxLength(64);
            entity.HasOne(publisher => publisher.Owner).WithMany().HasForeignKey(publisher => publisher.OwnerUserId).OnDelete(DeleteBehavior.Restrict);
            entity.HasOne<Bundle>().WithMany()
                .HasForeignKey(publisher => new { publisher.StarterKitNamespace, publisher.StarterKitBundleId })
                .OnDelete(DeleteBehavior.SetNull);
        });

        modelBuilder.Entity<TeamMember>(entity =>
        {
            entity.HasKey(member => new { member.Namespace, member.UserId });
            entity.Property(member => member.Namespace).HasMaxLength(16);
            entity.Property(member => member.Role).HasConversion<string>().HasMaxLength(16);
            entity.HasIndex(member => member.UserId);
            entity.HasOne<Publisher>().WithMany().HasForeignKey(member => member.Namespace).OnDelete(DeleteBehavior.Cascade);
            entity.HasOne(member => member.User).WithMany().HasForeignKey(member => member.UserId).OnDelete(DeleteBehavior.Cascade);
        });

        modelBuilder.Entity<TeamGroupBinding>(entity =>
        {
            entity.HasKey(binding => new { binding.Namespace, binding.Group });
            entity.Property(binding => binding.Namespace).HasMaxLength(16);
            entity.Property(binding => binding.Group).HasMaxLength(256);
            entity.Property(binding => binding.Role).HasConversion<string>().HasMaxLength(16);
            entity.Property(binding => binding.AddedBy).HasMaxLength(256);
            entity.HasOne<Publisher>().WithMany().HasForeignKey(binding => binding.Namespace).OnDelete(DeleteBehavior.Cascade);
        });

        modelBuilder.Entity<NamespacePublisher>(entity =>
        {
            entity.HasKey(machine => new { machine.Namespace, machine.Subject });
            entity.Property(machine => machine.Namespace).HasMaxLength(16);
            entity.Property(machine => machine.Subject).HasMaxLength(256);
            entity.Property(machine => machine.AddedBy).HasMaxLength(256);
            entity.HasIndex(machine => machine.Subject);
            entity.HasOne<Publisher>().WithMany().HasForeignKey(machine => machine.Namespace).OnDelete(DeleteBehavior.Cascade);
        });

        modelBuilder.Entity<ApiToken>(entity =>
        {
            entity.Property(token => token.Name).HasMaxLength(64);
            entity.Property(token => token.Prefix).HasMaxLength(16);
            entity.Property(token => token.Hash).HasMaxLength(64);
            entity.Property(token => token.Scope).HasConversion<string>().HasMaxLength(16);
            entity.Property(token => token.Namespace).HasMaxLength(16);
            entity.Property(token => token.BundleNamespace).HasMaxLength(16);
            entity.Property(token => token.BundleId).HasMaxLength(64);
            entity.HasIndex(token => token.Hash).IsUnique();
            entity.HasIndex(token => token.Namespace);
            entity.HasOne<Publisher>().WithMany().HasForeignKey(token => token.Namespace).OnDelete(DeleteBehavior.Cascade);
            entity.HasOne<Bundle>().WithMany().HasForeignKey(token => new { token.BundleNamespace, token.BundleId }).OnDelete(DeleteBehavior.Cascade);
            entity.HasOne(token => token.CreatedBy).WithMany().HasForeignKey(token => token.CreatedByUserId).OnDelete(DeleteBehavior.Restrict);
        });

        modelBuilder.Entity<Bundle>(entity =>
        {
            entity.HasKey(bundle => new { bundle.Namespace, bundle.BundleId });
            entity.Property(bundle => bundle.Namespace).HasMaxLength(16);
            entity.Property(bundle => bundle.BundleId).HasMaxLength(64);
            entity.Property(bundle => bundle.Name).HasMaxLength(120);
            entity.Property(bundle => bundle.Description).HasMaxLength(1024);
            entity.Property(bundle => bundle.UpdatedBy).HasMaxLength(256);
            entity.Ignore(bundle => bundle.CanonicalId);
            entity.HasOne<Publisher>().WithMany().HasForeignKey(bundle => bundle.Namespace).OnDelete(DeleteBehavior.Cascade);
        });

        modelBuilder.Entity<Package>(entity =>
        {
            entity.Property(package => package.Namespace).HasMaxLength(16);
            entity.Property(package => package.PackageId).HasMaxLength(64);
            entity.Property(package => package.Name).HasMaxLength(120);
            entity.Property(package => package.Description).HasMaxLength(1024);
            entity.Property(package => package.RevokedBy).HasMaxLength(256);
            entity.Property(package => package.DeprecatedReplacedBy).HasMaxLength(81);
            entity.Property(package => package.DeprecationMessage).HasMaxLength(1024);
            entity.HasIndex(package => new { package.Namespace, package.PackageId }).IsUnique();
            entity.Ignore(package => package.CanonicalId);
            entity.HasOne<Publisher>().WithMany().HasForeignKey(package => package.Namespace).OnDelete(DeleteBehavior.Restrict);
        });

        modelBuilder.Entity<PackageVersion>(entity =>
        {
            entity.Property(version => version.Version).HasMaxLength(64);
            entity.Property(version => version.StoragePath).HasMaxLength(512);
            entity.Property(version => version.ArchiveDigest).HasMaxLength(64);
            entity.Property(version => version.ManifestJson).HasColumnType("jsonb");
            entity.Property(version => version.PublishedBy).HasMaxLength(256);
            entity.Property(version => version.Changelog).HasMaxLength(4096);
            entity.Property(version => version.McpServersJson).HasColumnType("jsonb");
            entity.Property(version => version.SkillsJson).HasColumnType("jsonb");
            entity.Property(version => version.McpApproval).HasConversion<string>().HasMaxLength(16);
            entity.Property(version => version.McpReviewedBy).HasMaxLength(256);
            entity.Property(version => version.McpReviewNote).HasMaxLength(2048);
            entity.Property(version => version.SourceRepoUrl).HasMaxLength(512);
            entity.Property(version => version.SourceBranch).HasMaxLength(256);
            entity.Property(version => version.SourcePath).HasMaxLength(512);
            entity.Property(version => version.SourceCommit).HasMaxLength(64);
            entity.Property(version => version.PurgedBy).HasMaxLength(256);
            entity.HasIndex(version => new { version.PackageId, version.Version }).IsUnique();
            entity.HasIndex(version => version.McpApproval);
            entity.HasOne(version => version.Package)
                .WithMany(package => package.Versions)
                .HasForeignKey(version => version.PackageId)
                .OnDelete(DeleteBehavior.Cascade);
        });

        modelBuilder.Entity<ClientEvent>(entity =>
        {
            entity.Property(clientEvent => clientEvent.Kind).HasMaxLength(16);
            entity.Property(clientEvent => clientEvent.ClientVersion).HasMaxLength(64);
            entity.Property(clientEvent => clientEvent.PackageId).HasMaxLength(81);
            entity.Property(clientEvent => clientEvent.Version).HasMaxLength(64);
            entity.Property(clientEvent => clientEvent.FromVersion).HasMaxLength(64);
            entity.HasIndex(clientEvent => new { clientEvent.UserId, clientEvent.Kind, clientEvent.OccurredAt, clientEvent.PackageId }).IsUnique();
            entity.HasIndex(clientEvent => new { clientEvent.Kind, clientEvent.PackageId, clientEvent.OccurredAt });
            entity.HasOne<User>().WithMany().HasForeignKey(clientEvent => clientEvent.UserId).OnDelete(DeleteBehavior.Cascade);
        });

        modelBuilder.Entity<Heartbeat>(entity =>
        {
            entity.HasKey(heartbeat => new { heartbeat.UserId, heartbeat.Device });
            entity.Property(heartbeat => heartbeat.Device).HasMaxLength(120);
            entity.Property(heartbeat => heartbeat.InstalledVersionsJson).HasColumnType("jsonb");
            entity.Property(heartbeat => heartbeat.ClientVersion).HasMaxLength(64);
            entity.Property(heartbeat => heartbeat.OsBuild).HasMaxLength(120);
            entity.Property(heartbeat => heartbeat.Environment).HasMaxLength(32);
            entity.Property(heartbeat => heartbeat.ChecksJson).HasColumnType("jsonb");
            entity.HasOne<User>().WithMany().HasForeignKey(heartbeat => heartbeat.UserId).OnDelete(DeleteBehavior.Cascade);
        });

        modelBuilder.Entity<McpUsage>(entity =>
        {
            entity.HasKey(usage => new { usage.Day, usage.Server, usage.Tool, usage.App, usage.Environment, usage.Subject });
            entity.Property(usage => usage.Server).HasMaxLength(81);
            entity.Property(usage => usage.Tool).HasMaxLength(128);
            entity.Property(usage => usage.App).HasMaxLength(64);
            entity.Property(usage => usage.Environment).HasMaxLength(32);
            entity.Property(usage => usage.Subject).HasMaxLength(64);
            entity.Property(usage => usage.ErrorsJson).HasColumnType("jsonb");
            entity.HasIndex(usage => new { usage.Server, usage.Day });
        });

        modelBuilder.Entity<AccessRule>(entity =>
        {
            entity.HasKey(rule => rule.Target);
            entity.Property(rule => rule.Target).HasMaxLength(81);
            entity.Property(rule => rule.Visibility).HasConversion<string>().HasMaxLength(16);
            entity.Property(rule => rule.UpdatedBy).HasMaxLength(256);
            entity.HasMany(rule => rule.Users).WithOne().HasForeignKey(user => user.Target).OnDelete(DeleteBehavior.Cascade);
        });

        modelBuilder.Entity<AccessRuleUser>(entity =>
        {
            entity.HasKey(user => new { user.Target, user.UserId });
            entity.Property(user => user.Target).HasMaxLength(81);
            entity.HasIndex(user => user.UserId);
            entity.HasOne(user => user.User).WithMany().HasForeignKey(user => user.UserId).OnDelete(DeleteBehavior.Cascade);
        });

        modelBuilder.Entity<PackageReport>(entity =>
        {
            entity.Property(report => report.Reason).HasMaxLength(2048);
            entity.Property(report => report.ResolvedBy).HasMaxLength(256);
            entity.Property(report => report.Note).HasMaxLength(2048);
            entity.HasIndex(report => report.PackageId);
            entity.HasOne(report => report.Package).WithMany().HasForeignKey(report => report.PackageId).OnDelete(DeleteBehavior.Cascade);
            entity.HasOne(report => report.Reporter).WithMany().HasForeignKey(report => report.ReporterUserId).OnDelete(DeleteBehavior.Cascade);
        });

        modelBuilder.Entity<Feedback>(entity =>
        {
            entity.Property(feedback => feedback.Kind).HasConversion<string>().HasMaxLength(16);
            entity.Property(feedback => feedback.Status).HasConversion<string>().HasMaxLength(16);
            entity.Property(feedback => feedback.Text).HasMaxLength(4000);
            entity.Property(feedback => feedback.ContextJson).HasColumnType("jsonb");
            entity.Property(feedback => feedback.ResolvedBy).HasMaxLength(256);
            entity.HasIndex(feedback => new { feedback.PackageId, feedback.Status });
            entity.HasIndex(feedback => feedback.SubmittedByUserId);
            entity.HasOne(feedback => feedback.Package).WithMany().HasForeignKey(feedback => feedback.PackageId).OnDelete(DeleteBehavior.Cascade);
            entity.HasOne(feedback => feedback.SubmittedBy).WithMany().HasForeignKey(feedback => feedback.SubmittedByUserId).OnDelete(DeleteBehavior.Cascade);
        });

        modelBuilder.Entity<Notification>(entity =>
        {
            entity.Property(notification => notification.Kind).HasMaxLength(32);
            entity.Property(notification => notification.Text).HasMaxLength(512);
            entity.Property(notification => notification.Link).HasMaxLength(256);
            entity.HasIndex(notification => new { notification.UserId, notification.Id });
            entity.HasOne<User>().WithMany().HasForeignKey(notification => notification.UserId).OnDelete(DeleteBehavior.Cascade);
        });

        modelBuilder.Entity<AuditEvent>(entity =>
        {
            entity.Property(audit => audit.Actor).HasMaxLength(256);
            entity.Property(audit => audit.Action).HasMaxLength(32);
            entity.Property(audit => audit.Target).HasMaxLength(256);
            entity.Property(audit => audit.Detail).HasMaxLength(1024);
        });

        modelBuilder.Entity<Block>(entity =>
        {
            entity.HasKey(block => block.UserId);
            entity.Property(block => block.BlockedBy).HasMaxLength(256);
            entity.Property(block => block.Reason).HasMaxLength(1024);
            entity.HasOne(block => block.User).WithMany().HasForeignKey(block => block.UserId).OnDelete(DeleteBehavior.Cascade);
        });
    }
}
