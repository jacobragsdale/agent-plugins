import { Component, computed, effect, inject, input, linkedSignal, resource, signal, untracked } from "@angular/core";
import { MatButtonModule } from "@angular/material/button";
import { MatFormFieldModule } from "@angular/material/form-field";
import { MatInputModule } from "@angular/material/input";
import { MatProgressBarModule } from "@angular/material/progress-bar";
import { MatSnackBar } from "@angular/material/snack-bar";
import { Router, RouterLink } from "@angular/router";
import type { PublishForm, Visibility } from "../api";
import { Api, ApiError, versionFiles } from "../api";
import type { Bump } from "../format";
import { idPattern, nextVersion, packageIdFor, slugify } from "../format";
import type { ServerForm } from "../mcp";
import { emptyServer, mcpFormProblems, mcpJsonText, parseMcpJson } from "../mcp";
import { Session } from "../session";
import { Icon } from "../shared/icon";
import { runTask } from "../shared/tasks";
import { McpPreview, McpServerEditor } from "./mcp-editor-parts";
import { Problem, PublishTarget, VersionFields } from "./publish-parts";

function valueOf(event: Event): string {
  return event.target instanceof HTMLInputElement || event.target instanceof HTMLTextAreaElement ? event.target.value : "";
}

/** The live version's mcp.json, read to start a new version from. */
interface LiveDocument {
  readonly path: string;
  readonly servers: readonly ServerForm[] | null;
}

/**
 * Publishes an MCP server from a form: remote (an address, sign-in, headers) or local (a command), with what
 * each person has to set up. It writes one mcp.json and publishes it like any upload, previewing what
 * people will see and the file itself as the publisher types.
 */
@Component({
  selector: "app-mcp-publish",
  imports: [RouterLink, MatButtonModule, MatFormFieldModule, MatInputModule, MatProgressBarModule, Icon, McpServerEditor, McpPreview, PublishTarget, VersionFields, Problem],
  template: `
    <div class="page stack">
      <header>
        <h1>{{ heading() }}</h1>
        <p class="lead">An MCP server lets the assistant use a tool. Describe where it runs and what people need; the preview shows what they'll see.</p>
      </header>

      @if (session.me() === null) {
        <mat-progress-bar mode="indeterminate" aria-label="Loading" [hidden]="session.state().kind !== 'loading'" />
        <p class="muted" [hidden]="session.state().kind === 'loading'">Sign in on your work PC to publish.</p>
      } @else if (blocked(); as reason) {
        <div class="card stack">
          <h2>{{ reason }}</h2>
          <p><a mat-flat-button [routerLink]="['/p', ns(), pkg()]">Back to it</a></p>
        </div>
      } @else {
        <form class="columns" (submit)="submit($event)" (input)="edited.set(true)">
          <div class="stack">
            @if (!editing()) {
              <app-publish-target [spaces]="spaces()" [hasTeam]="hasTeam()" [(space)]="space" [(visibility)]="visibility" />
            }
            <div class="card stack">
              @if (!editing()) {
                <mat-form-field appearance="outline">
                  <mat-label>Name</mat-label>
                  <input matInput required maxlength="120" placeholder="Data warehouse" [value]="title()" (input)="title.set(value($event))" />
                </mat-form-field>
              }
              <mat-form-field appearance="outline">
                <mat-label>What it lets the assistant do</mat-label>
                <textarea matInput required rows="2" maxlength="1024" [value]="description()" (input)="description.set(value($event))"></textarea>
                <mat-hint>Shown in search and on its page, like “Query the data warehouse and list its tables.”</mat-hint>
              </mat-form-field>
            </div>

            @for (server of servers(); track $index) {
              <app-mcp-server-editor [server]="server" [problems]="problemsFor($index)" [removable]="servers().length > 1" (serverChange)="setServer($index, $event)" (remove)="removeServer($index)" />
            }
            <div>
              <button mat-stroked-button type="button" (click)="addServer()"><app-icon name="add" />Add another server</button>
            </div>

            <app-version-fields
              [isNew]="!editing()"
              [version]="version()"
              [space]="space()"
              [packageId]="packageId()"
              [idProblem]="idProblem()"
              [(bump)]="bump"
              [(changelog)]="changelog"
              [(tags)]="tags"
              [(idOverride)]="idOverride"
            />

            <app-problem [problem]="problem()" />
            <div class="row submit">
              <span class="muted">{{ stillNeeded() }}</span>
              <button mat-flat-button type="submit" [disabled]="!ready()"><app-icon name="check" />{{ submitting() ? "Sending…" : "Publish version " + version() }}</button>
              <a mat-button [routerLink]="cancelLink()">Cancel</a>
            </div>
          </div>

          <app-mcp-preview class="preview" [servers]="servers()" />
        </form>
      }
    </div>
  `,
  styles: `
    .columns {
      display: grid;
      grid-template-columns: minmax(0, 1fr) minmax(16rem, 24rem);
      gap: 2rem;
      align-items: start;
    }
    .preview {
      position: sticky;
      top: 1rem;
    }
    mat-form-field {
      width: 100%;
    }
    .submit {
      justify-content: flex-end;
    }
    @media (max-width: 900px) {
      .columns {
        grid-template-columns: 1fr;
      }
      .preview {
        position: static;
      }
    }
  `,
  host: { "(window:beforeunload)": "holdUnsaved($event)" }
})
export class McpPublishPage {
  /** Set for a new version of an existing package. */
  public readonly ns = input<string>();
  public readonly pkg = input<string>();
  /** The namespace to publish to, preselected when a team page sent the person here. */
  public readonly to = input<string>();

  protected readonly session = inject(Session);
  private readonly api = inject(Api);
  private readonly snackBar = inject(MatSnackBar);
  private readonly router = inject(Router);

  protected readonly editing = computed(() => this.pkg() !== undefined);
  protected readonly mine = resource({ loader: () => this.api.mine() });
  protected readonly existing = resource({
    params: () => {
      const ns = this.ns();
      const pkg = this.pkg();
      return ns !== undefined && pkg !== undefined ? { ns, pkg } : undefined;
    },
    loader: ({ params }) => this.api.package(params.ns, params.pkg)
  });
  /** Whether it's managed in Git, which the portal doesn't publish over. */
  private readonly view = resource({
    params: () => {
      const ns = this.ns();
      const pkg = this.pkg();
      return ns !== undefined && pkg !== undefined ? { ns, pkg } : undefined;
    },
    loader: ({ params }) => this.api.packageView(params.ns, params.pkg)
  });

  private readonly existingDetail = computed(() => (this.existing.hasValue() ? this.existing.value() : undefined));
  private readonly mineValue = computed(() => (this.mine.hasValue() ? this.mine.value() : undefined));

  /** The live mcp.json, to start the form from. */
  private readonly live = resource({
    params: () => {
      const detail = this.existingDetail();
      const version = detail?.liveVersion ?? null;
      return detail !== undefined && version !== null ? { files: versionFiles(detail.namespace, detail.packageId, version) } : undefined;
    },
    loader: async ({ params }): Promise<LiveDocument | null> => {
      const path = (await this.api.files(params.files)).find((file) => file.path.endsWith(".json") && file.path !== "agent-plugins.json")?.path;
      return path === undefined ? null : { path, servers: parseMcpJson(await this.api.fileText(params.files, path)) };
    }
  });
  private readonly liveDocument = computed(() => (this.live.hasValue() ? this.live.value() : null));

  protected readonly space = linkedSignal(() => this.ns() ?? this.to() ?? this.session.me()?.namespace ?? "");
  protected readonly visibility = linkedSignal<Visibility>(() => (this.space() === this.session.me()?.namespace ? "private" : "inherit"));
  protected readonly title = signal("");
  protected readonly description = signal("");
  protected readonly servers = signal<readonly ServerForm[]>([emptyServer()]);
  protected readonly bump = signal<Bump>("minor");
  protected readonly changelog = signal("");
  protected readonly tags = signal("");
  protected readonly idOverride = signal<string | null>(null);
  protected readonly submitting = signal(false);
  protected readonly problem = signal<ApiError | null>(null);
  protected readonly edited = signal(false);

  protected readonly value = valueOf;
  protected readonly spaces = computed(() =>
    (this.mineValue()?.spaces ?? []).map((space) => ({
      namespace: space.namespace,
      label: `${space.lane === "personal" ? "Just me" : space.displayName} · ${space.visibility === "private" ? "private" : "everyone can see it"}`
    }))
  );
  protected readonly hasTeam = computed(() => this.mineValue()?.spaces.some((space) => space.lane === "team") === true);
  protected readonly heading = computed(() => {
    const name = this.existingDetail()?.name;
    return this.editing() ? `New version${name === undefined ? "" : `: ${name}`}` : "Publish an MCP server";
  });

  /** Why this package can't take a version from the form, if it can't. */
  protected readonly blocked = computed(() => {
    if (this.existingDetail()?.owned === false) {
      return "Only its team's publishers publish new versions. Send them feedback from its page instead.";
    }

    if (this.view.hasValue() && this.view.value().provenance?.managedByGit === true) {
      return "It's published from a Git repository, so changes go there. An owner can detach it from Git on its page to edit it here.";
    }

    const live = this.liveDocument();
    return this.live.hasValue() && (live?.servers ?? null) === null ? "Its files aren't a single mcp.json, so upload a new version instead." : null;
  });

  protected readonly packageId = computed(() => this.pkg() ?? this.idOverride() ?? packageIdFor(this.title(), this.space()));
  protected readonly version = computed(() => {
    const detail = this.existingDetail();
    return detail === undefined
      ? "1.0.0"
      : nextVersion(
          detail.versions.map((version) => version.version),
          this.bump()
        );
  });

  protected readonly idProblem = computed(() => {
    if (this.editing() || this.title().trim() === "") {
      return null;
    }

    const id = this.packageId();
    if (this.mineValue()?.packages.some((item) => item.namespace === this.space() && item.packageId === id) === true) {
      return `There's already a package called “${id}” there. Pick another name, or publish a new version of it from its page.`;
    }

    return idPattern.test(id) && id.length <= 64 ? null : "The package ID can only use lowercase letters, digits, and single hyphens. Set one under Technical details.";
  });

  protected readonly formProblems = computed(() => mcpFormProblems(this.servers()));

  protected problemsFor(index: number): ReturnType<typeof mcpFormProblems> {
    // Nothing nags before the publisher has typed.
    return this.edited() ? this.formProblems().filter((problem) => problem.path.startsWith(`servers[${String(index)}]`)) : [];
  }

  private readonly missing = computed(() => [
    ...(!this.editing() && this.title().trim() === "" ? ["a name"] : []),
    ...(this.description().trim() === "" ? ["what it lets the assistant do"] : []),
    ...(this.formProblems().length > 0 ? ["the fixes shown on each server"] : [])
  ]);
  protected readonly stillNeeded = computed(() => (this.missing().length === 0 ? "" : `Still needed: ${this.missing().join(", ")}.`));
  protected readonly ready = computed(() => !this.submitting() && this.missing().length === 0 && this.idProblem() === null && this.space() !== "" && (!this.editing() || this.existing.hasValue()));
  protected readonly cancelLink = computed(() => (this.editing() ? ["/p", this.space(), this.packageId()] : ["/library"]));

  constructor() {
    // A new version starts from the live one, unless the publisher already typed.
    effect(() => {
      const servers = this.liveDocument()?.servers ?? null;
      const detail = this.existingDetail();
      if (servers !== null && detail !== undefined && !untracked(this.edited)) {
        untracked(() => {
          this.servers.set(servers);
          this.title.set(detail.name);
          this.description.set(detail.description);
          this.tags.set(detail.tags.join(", "));
        });
      }
    });
  }

  protected setServer(index: number, server: ServerForm): void {
    this.servers.update((servers) => servers.map((existing, at) => (at === index ? server : existing)));
    this.edited.set(true);
  }

  protected removeServer(index: number): void {
    this.servers.update((servers) => servers.filter((_server, at) => at !== index));
    this.edited.set(true);
  }

  protected addServer(): void {
    this.servers.update((servers) => [...servers, emptyServer()]);
  }

  /** Asked by the route before an in-app navigation leaves the page. */
  public mayLeave(): boolean {
    return !this.edited() || window.confirm("Leave this page? What you entered here isn't published.");
  }

  protected holdUnsaved(event: BeforeUnloadEvent): void {
    if (this.edited()) {
      event.preventDefault();
    }
  }

  protected submit(event: SubmitEvent): void {
    event.preventDefault();
    this.edited.set(true);
    if (this.ready()) {
      runTask(this.send());
    }
  }

  private async send(): Promise<void> {
    this.submitting.set(true);
    this.problem.set(null);
    try {
      const ns = this.space();
      const packageId = this.packageId();
      const published = await this.api.publish(ns, packageId, this.form(packageId));
      const message = published.waitingForPublicReview
        ? `Published version ${published.version}. You and the people you share it with can use it now; everyone else sees it once an admin approves it.`
        : `Published version ${published.version}.`;
      this.snackBar.open([message, ...published.warnings].join(" "), "OK", published.warnings.length > 0 ? {} : { duration: 8000 });
      this.edited.set(false);
      await this.router.navigate(["/p", ns, packageId]);
    } catch (error) {
      this.problem.set(ApiError.from(error));
      this.existing.reload();
    } finally {
      this.submitting.set(false);
    }
  }

  /** One mcp.json, under the live file's name for a new version, which the server publishes as the package's MCP server. */
  private form(packageId: string): PublishForm {
    const path = this.liveDocument()?.path ?? `${packageId}.json`;
    return {
      version: this.version(),
      changelog: this.changelog().trim(),
      tags: this.tags()
        .split(",")
        .map(slugify)
        .filter((tag) => tag.length > 0),
      files: [{ path, file: new File([mcpJsonText(this.servers())], path.split("/").pop() ?? path, { type: "application/json" }) }],
      name: this.title().trim(),
      description: this.description().trim(),
      ...(this.editing() ? {} : { visibility: this.visibility() })
    };
  }
}
