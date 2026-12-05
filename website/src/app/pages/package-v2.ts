import { Component, computed, inject, input, output } from "@angular/core";
import { MatButtonModule } from "@angular/material/button";
import { MatDialog } from "@angular/material/dialog";
import { MatSnackBar } from "@angular/material/snack-bar";
import { RouterLink } from "@angular/router";
import type { Deprecation, PackageView, Provenance } from "../api";
import { Api, ApiError } from "../api";
import { repoFolderUrl } from "../catalog";
import { trustCopy } from "../trust";
import { prompt } from "../shared/dialogs";
import { Icon } from "../shared/icon";
import type { InboxItem } from "../shared/feedback-inbox";
import { FeedbackInbox } from "../shared/feedback-inbox";
import { McpServerFacts } from "../shared/mcp-server-facts";
import { runTask } from "../shared/tasks";
import { PackageReports } from "./package-parts";

/** Feedback from the people who use it and, for its owners, problem reports that also went to the admins. */
@Component({
  selector: "app-package-feedback",
  imports: [FeedbackInbox, PackageReports],
  template: `
    <app-feedback-inbox [items]="items()" [canResolve]="owner()" (changed)="changed.emit()" />
    @if (owner()) {
      <h2>Reports to the admins</h2>
      <app-package-reports [ns]="ns()" [pkg]="pkg()" (changed)="changed.emit()" />
    }
  `,
  styles: `
    :host {
      display: grid;
      gap: 1rem;
      padding-top: 1rem;
    }
    h2 {
      margin: 1rem 0 0;
    }
  `
})
export class PackageFeedback {
  public readonly ns = input.required<string>();
  public readonly pkg = input.required<string>();
  public readonly items = input.required<readonly InboxItem[]>();
  public readonly owner = input.required<boolean>();
  public readonly changed = output();
}

/** Where a deprecated package points people, and for its owners the way back. */
@Component({
  selector: "app-deprecation-notice",
  imports: [RouterLink, MatButtonModule],
  template: `
    <p><strong>Deprecated.</strong> {{ text() }}</p>
    <div class="row">
      @if (replacement(); as target) {
        <a mat-flat-button [routerLink]="target">Switch to replacement</a>
      }
      @if (owner()) {
        <button mat-button type="button" (click)="undo()">Undo deprecation</button>
      }
    </div>
  `,
  styles: `
    p {
      margin: 0;
    }
  `,
  host: { class: "notice stack", role: "note" }
})
export class DeprecationNotice {
  public readonly ns = input.required<string>();
  public readonly pkg = input.required<string>();
  public readonly deprecated = input.required<Deprecation>();
  public readonly owner = input.required<boolean>();
  public readonly changed = output();

  private readonly api = inject(Api);
  private readonly snackBar = inject(MatSnackBar);

  protected readonly replacement = computed(() => {
    const [ns, pkg] = (this.deprecated().replacedBy ?? "").split("/");
    return ns === undefined || ns === "" || pkg === undefined || pkg === "" ? null : ["/p", ns, pkg];
  });

  protected readonly text = computed(() => {
    const deprecated = this.deprecated();
    const message = deprecated.message ?? "";
    if (message !== "") {
      return message;
    }

    return (deprecated.replacedBy ?? "") === "" ? "Its publishers no longer look after it." : `Its publishers recommend ${deprecated.replacedBy ?? ""} instead.`;
  });

  protected undo(): void {
    runTask(this.clear());
  }

  private async clear(): Promise<void> {
    try {
      await this.api.setDeprecation(this.ns(), this.pkg(), null);
      this.snackBar.open("It shows up in search again.", undefined, { duration: 4000 });
      this.changed.emit();
    } catch (error) {
      this.snackBar.open(ApiError.from(error).message, "Dismiss");
    }
  }
}

/** A package published from a repository: where, and for its owners the way to edit it here instead. */
@Component({
  selector: "app-git-provenance",
  imports: [MatButtonModule, Icon],
  template: `
    <span class="badge team"><app-icon name="code" />Managed in Git</span>
    <a [href]="folder()" target="_blank" rel="noopener">{{ where() }}</a>
    @if (owner()) {
      <span class="spacer"></span>
      <button mat-button type="button" (click)="detach()">Detach from Git</button>
    }
  `,
  host: { class: "row" }
})
export class GitProvenance {
  public readonly ns = input.required<string>();
  public readonly pkg = input.required<string>();
  public readonly name = input.required<string>();
  public readonly provenance = input.required<Provenance>();
  public readonly owner = input.required<boolean>();
  public readonly changed = output();

  private readonly api = inject(Api);
  private readonly dialog = inject(MatDialog);
  private readonly snackBar = inject(MatSnackBar);

  protected readonly folder = computed(() => repoFolderUrl(this.provenance()));
  protected readonly where = computed(() => {
    const source = this.provenance();
    const commit = (source.sourceCommit ?? "").slice(0, 7);
    return [source.sourcePath ?? "Repository", source.sourceBranch ?? "", commit === "" ? "" : `at ${commit}`].filter((part) => part !== "").join(" · ");
  });

  protected detach(): void {
    runTask(this.confirmDetach());
  }

  private async confirmDetach(): Promise<void> {
    const confirmed = await prompt(this.dialog, {
      title: `Detach ${this.name()} from Git?`,
      message: "Its publishers can then edit it and upload new versions here. Remove its folder from the repository, or the next pipeline run fails instead of publishing over the portal's versions.",
      confirm: "Detach"
    });
    if (confirmed === undefined) {
      return;
    }

    try {
      await this.api.detachGit(this.ns(), this.pkg());
      this.snackBar.open(`${this.name()} is edited here from now on.`, undefined, { duration: 5000 });
      this.changed.emit();
    } catch (error) {
      this.snackBar.open(ApiError.from(error).message, "Dismiss");
    }
  }
}

/** The MCP servers of a package: what they connect to or run, how risky that is, and what each person sets up. */
@Component({
  selector: "app-mcp-section",
  imports: [McpServerFacts],
  template: `
    @if (servers().length > 0) {
      <h2>{{ servers().length === 1 ? "MCP server" : "MCP servers" }}</h2>
      @if (trust(); as copy) {
        <p class="row">
          <span [class]="copy.badge">{{ copy.label }}</span> {{ copy.summary }}
        </p>
        <p class="muted">{{ copy.detail }}</p>
      }
      @for (server of servers(); track server.name) {
        <app-mcp-server-facts [server]="server" />
      }
    }
  `,
  styles: `
    :host {
      display: grid;
      gap: 0.75rem;
    }
    :host:not(:empty) {
      padding-top: 1rem;
    }
    h2,
    p {
      margin: 0;
    }
  `
})
export class McpSection {
  /** Null while the V2 detail loads, or when the server doesn't have it. */
  public readonly view = input.required<PackageView | null>();

  protected readonly servers = computed(() => this.view()?.mcpServers ?? []);
  protected readonly trust = computed(() => trustCopy(this.view()?.trustTier, this.servers()));
}

/** Above the tabs: a deprecation and where it went, and the repository a Git-managed package comes from. */
@Component({
  selector: "app-package-notices",
  imports: [DeprecationNotice, GitProvenance],
  template: `
    @if (view()?.deprecated; as deprecated) {
      <app-deprecation-notice [ns]="ns()" [pkg]="pkg()" [deprecated]="deprecated" [owner]="owner()" (changed)="changed.emit()" />
    }
    @if (view()?.provenance; as provenance) {
      <app-git-provenance [ns]="ns()" [pkg]="pkg()" [name]="name()" [provenance]="provenance" [owner]="owner() && provenance.managedByGit" (changed)="changed.emit()" />
    }
  `,
  styles: `
    :host {
      display: grid;
      gap: 1rem;
    }
  `
})
export class PackageNotices {
  public readonly ns = input.required<string>();
  public readonly pkg = input.required<string>();
  public readonly name = input.required<string>();
  public readonly view = input.required<PackageView | null>();
  public readonly owner = input.required<boolean>();
  public readonly changed = output();
}
