import { Component, computed, effect, inject, input, linkedSignal, resource } from "@angular/core";
import { MatButtonModule } from "@angular/material/button";
import { MatDialog } from "@angular/material/dialog";
import { MatProgressBarModule } from "@angular/material/progress-bar";
import { MatSnackBar } from "@angular/material/snack-bar";
import { MatTabsModule } from "@angular/material/tabs";
import { Title } from "@angular/platform-browser";
import { RouterLink } from "@angular/router";
import type { FeedbackKind, PackageVersion } from "../api";
import type { InboxItem } from "../shared/feedback-inbox";
import { Api, ApiError, versionFiles } from "../api";
import { newestFirst } from "../format";
import { Session } from "../session";
import { prompt } from "../shared/dialogs";
import { Icon } from "../shared/icon";
import { kindLabel } from "../catalog";
import { spaceWords } from "../shared/share-dialog";
import { packageStatus } from "../shared/status";
import { runTask } from "../shared/tasks";
import { OwnerPanel, PackageHeader, PackageSide, PackageUsage, VersionFiles, VersionList } from "./package-parts";
import { McpSection, PackageFeedback, PackageNotices, PackageReports } from "./package-v2";

@Component({
  selector: "app-package",
  imports: [
    RouterLink,
    MatButtonModule,
    MatProgressBarModule,
    MatTabsModule,
    Icon,
    PackageHeader,
    OwnerPanel,
    VersionFiles,
    VersionList,
    PackageUsage,
    PackageSide,
    PackageNotices,
    PackageFeedback,
    McpSection,
    PackageReports
  ],
  templateUrl: "./package.html",
  styleUrl: "./package.scss"
})
export class PackagePage {
  public readonly ns = input.required<string>();
  public readonly pkg = input.required<string>();

  protected readonly session = inject(Session);
  private readonly api = inject(Api);
  private readonly dialog = inject(MatDialog);
  private readonly snackBar = inject(MatSnackBar);

  protected readonly detail = resource({ params: () => ({ ns: this.ns(), pkg: this.pkg() }), loader: ({ params }) => this.api.package(params.ns, params.pkg) });
  // Reading value() from a resource that failed to load throws, so a missing package reads this.
  protected readonly detailValue = computed(() => (this.detail.hasValue() ? this.detail.value() : null));
  protected readonly managedByGit = computed(() => this.detailValue()?.managedByGit === true);
  protected readonly deprecated = computed(() => (this.detailValue()?.deprecated ?? null) !== null);

  protected readonly loadProblem = computed(() => (this.detail.error() === undefined ? null : ApiError.from(this.detail.error())));

  protected readonly owner = computed(() => {
    if (this.detail.hasValue()) {
      return this.detail.value().owned;
    }

    const me = this.session.me();
    return me !== null && (me.admin || me.namespaces.includes(this.ns()));
  });

  /** The live version, if people can install it. */
  private readonly liveVersion = computed(() => {
    const detail = this.detailValue();
    return detail === null || detail.revoked ? null : detail.version;
  });
  protected readonly live = computed(() => this.liveVersion() !== null);
  protected readonly canReport = computed(() => this.session.me() !== null && !this.owner());
  /** Back to the section it belongs to: MCP Servers for a server alone, Skills otherwise. */
  private readonly serverOnly = computed(() => this.detailValue()?.kind === "mcp");
  protected readonly backLink = computed(() => [this.serverOnly() ? "/mcp" : "/skills"]);
  protected readonly backLabel = computed(() => (this.serverOnly() ? "All MCP servers" : "All skills"));
  protected readonly space = computed(() => spaceWords(this.session.me(), this.ns(), this.detailValue()?.publisher.displayName ?? this.ns()));

  /** A pack's skills, each installable on its own; empty for a single skill. */
  protected readonly packSkills = computed(() => {
    const skills = (this.detailValue()?.components ?? []).filter((component) => component.kind === "skill").map((component) => component.name);
    return skills.length > 1 ? skills : [];
  });

  /** The live version is one SKILL.md (beside the manifest the server writes), so the browser editor can change it. */
  protected readonly liveFiles = resource({
    params: () => {
      const live = this.liveVersion();
      return this.owner() && live !== null ? { files: versionFiles(this.ns(), this.pkg(), live) } : undefined;
    },
    loader: ({ params }) => this.api.files(params.files)
  });

  private readonly ownFiles = computed(() => (this.liveFiles.hasValue() ? this.liveFiles.value().filter((file) => file.path !== "agent-plugins.json") : []));
  protected readonly editable = computed(() => this.ownFiles().length === 1 && this.ownFiles()[0]?.path.endsWith("SKILL.md") === true);
  /** One mcp.json and nothing else, so the MCP server form can open it. */
  protected readonly mcpEditable = computed(() => this.ownFiles().length === 1 && this.ownFiles()[0]?.path.endsWith(".json") === true);

  protected readonly stats = resource({ params: () => (this.owner() && this.live() ? { ns: this.ns(), pkg: this.pkg() } : undefined), loader: ({ params }) => this.api.stats(params.ns, params.pkg) });

  protected readonly usage = computed(() => (this.stats.hasValue() ? this.stats.value() : null));

  /** Publishers get every item; anyone else their own. */
  protected readonly feedback = resource({
    params: () => (this.session.me() === null ? undefined : { ns: this.ns(), pkg: this.pkg() }),
    loader: ({ params }) => this.api.feedback(params.ns, params.pkg)
  });
  protected readonly inbox = computed<readonly InboxItem[]>(() => {
    const items = this.feedback.hasValue() ? this.feedback.value() : [];
    const name = this.detailValue()?.name ?? this.pkg();
    return items.map((feedback) => ({ feedback, packageId: `${this.ns()}/${this.pkg()}`, packageName: name, gitManaged: this.managedByGit() }));
  });
  protected readonly showFeedback = computed(() => this.owner() || this.inbox().length > 0);
  protected readonly feedbackLabel = computed(() => {
    const open = this.inbox().filter((item) => item.feedback.status === "open").length;
    return open === 0 ? "Feedback" : `Feedback (${String(open)})`;
  });

  /** Problems reported with it, for its publishers and the admins; unresolved first. */
  protected readonly reports = resource({ params: () => (this.owner() ? { ns: this.ns(), pkg: this.pkg() } : undefined), loader: ({ params }) => this.api.packageReports(params.ns, params.pkg) });
  protected readonly reportList = computed(() => (this.reports.hasValue() ? this.reports.value() : []));
  protected readonly reportsProblem = computed(() => (this.reports.error() === undefined ? null : ApiError.from(this.reports.error()).message));
  protected readonly reportsLabel = computed(() => {
    const open = this.reportList().filter((report) => report.resolvedAt === null).length;
    return open === 0 ? "Problem reports" : `Problem reports (${String(open)})`;
  });

  protected readonly versions = computed<readonly PackageVersion[]>(() => {
    if (!this.detail.hasValue()) {
      return [];
    }

    const detail = this.detail.value();
    return newestFirst(detail.versions.map((version) => version.version)).flatMap((number) => detail.versions.filter((version) => version.version === number));
  });

  /** Readers see the live version; owners start on the newest one that isn't withdrawn. */
  protected readonly shown = linkedSignal<string | null>(() => {
    if (!this.detail.hasValue()) {
      return null;
    }

    const live = this.detail.value().version;
    return this.owner() ? (this.versions().find((version) => !version.yanked)?.version ?? live) : live;
  });

  protected readonly shownVersion = computed(() => this.versions().find((version) => version.version === this.shown()) ?? null);
  protected readonly ownerStatus = computed(() => (this.owner() && this.detail.hasValue() ? packageStatus(this.detail.value()) : null));
  protected readonly kinds = computed(() => {
    const detail = this.detailValue();
    return detail === null ? "" : kindLabel(detail);
  });

  constructor() {
    const title = inject(Title);
    effect(() => {
      const name = this.detailValue()?.name;
      if (name !== undefined) {
        title.setTitle(`${name} · Agent Plugins`);
      }
    });
  }

  /** A report was resolved: its count changes here and in the top bar. */
  protected reportsChanged(): void {
    this.reports.reload();
    runTask(this.session.refreshMe());
  }

  /** Something the owner changed. */
  protected reload(): void {
    this.detail.reload();
  }

  protected purge(version: PackageVersion): void {
    runTask(this.confirmPurge(version));
  }

  protected withdraw(version: PackageVersion): void {
    runTask(this.confirmWithdraw(version));
  }

  protected restore(version: PackageVersion): void {
    runTask(this.confirmRestore(version));
  }

  protected report(): void {
    runTask(this.sendReport());
  }

  protected giveFeedback(kind: FeedbackKind): void {
    runTask(this.sendFeedback(kind));
  }

  private async sendFeedback(kind: FeedbackKind): Promise<void> {
    for (let draft = ""; ;) {
      const text = await prompt(
        this.dialog,
        kind === "bug"
          ? {
              title: "Report a bug",
              message: "Tell its publishers what went wrong: what you asked, what happened, and which app. They see your name and the version you have.",
              confirm: "Send",
              field: { label: "What went wrong?", hint: "Up to 4,000 characters", required: true, value: draft }
            }
          : {
              title: "Suggest an improvement",
              message: "What would make it more useful? Its publishers see your name and can mark it resolved.",
              confirm: "Send",
              field: { label: "Your idea", hint: "Up to 4,000 characters", required: true, value: draft }
            }
      );
      if (text === undefined) {
        return;
      }

      try {
        await this.api.sendFeedback(this.ns(), this.pkg(), kind, text, { version: this.detail.value()?.version ?? null });
        this.snackBar.open("Thanks. Its publishers have your feedback.", undefined, { duration: 4000 });
        this.feedback.reload();
        return;
      } catch (error) {
        draft = text;
        this.snackBar.open(`${ApiError.from(error).message} Your text is still there; send it again or cancel.`, "Dismiss");
      }
    }
  }

  private async confirmPurge(version: PackageVersion): Promise<void> {
    const confirmed = await prompt(this.dialog, {
      title: `Purge version ${version.version}?`,
      message:
        "Its files are deleted for good, from storage, and its number can't be used again. PCs that have it keep their copy until the next version reaches them; remove the package from every PC as well if the files must go everywhere.",
      confirm: "Purge",
      danger: true
    });
    if (confirmed === undefined) {
      return;
    }

    try {
      await this.api.purgeVersion(this.ns(), this.pkg(), version.version);
      this.snackBar.open(`Version ${version.version} purged.`, undefined, { duration: 4000 });
      this.detail.reload();
    } catch (error) {
      this.snackBar.open(ApiError.from(error).message, "Dismiss");
    }
  }

  private async confirmWithdraw(version: PackageVersion): Promise<void> {
    const live = version.version === this.detail.value()?.version;
    const confirmed = await prompt(this.dialog, {
      title: `Withdraw version ${version.version}?`,
      message: live
        ? "The previous version, if any, becomes the live one again, and PCs that have this one go back to it at their next check."
        : "It will no longer be offered to anyone. You can restore it later.",
      confirm: "Withdraw",
      danger: true
    });
    if (confirmed === undefined) {
      return;
    }

    try {
      await this.api.withdraw(this.ns(), this.pkg(), version.version);
      this.snackBar.open(`Version ${version.version} withdrawn.`, undefined, { duration: 4000 });
      this.detail.reload();
    } catch (error) {
      this.snackBar.open(ApiError.from(error).message, "Dismiss");
    }
  }

  private async confirmRestore(version: PackageVersion): Promise<void> {
    const confirmed = await prompt(this.dialog, {
      title: `Restore version ${version.version}?`,
      message: "It will be offered again. If it's the newest version, it becomes the live one.",
      confirm: "Restore"
    });
    if (confirmed === undefined) {
      return;
    }

    try {
      await this.api.restore(this.ns(), this.pkg(), version.version);
      this.snackBar.open(`Version ${version.version} restored.`, undefined, { duration: 4000 });
      this.detail.reload();
    } catch (error) {
      this.snackBar.open(ApiError.from(error).message, "Dismiss");
    }
  }

  private async sendReport(): Promise<void> {
    // A send that fails opens the dialog again with the text kept, so nothing typed is lost.
    for (let draft = ""; ;) {
      const reason = await prompt(this.dialog, {
        title: "Report it to the admins",
        message: "For something harmful, misleading, or private that shouldn't be shared. Its owners see the report too. For a bug or an idea, send feedback instead.",
        confirm: "Send report",
        field: { label: "What's wrong?", hint: "Up to 2,048 characters", required: true, value: draft }
      });
      if (reason === undefined) {
        return;
      }

      try {
        await this.api.report(this.ns(), this.pkg(), reason);
        this.snackBar.open("Thanks. The owners and the admins have your report.", undefined, { duration: 4000 });
        return;
      } catch (error) {
        draft = reason;
        this.snackBar.open(`${ApiError.from(error).message} Your text is still there; send it again or cancel.`, "Dismiss");
      }
    }
  }
}
