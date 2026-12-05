import { Component, computed, inject, input, output, resource, signal } from "@angular/core";
import { MatButtonModule } from "@angular/material/button";
import { MatDialog } from "@angular/material/dialog";
import { MatFormFieldModule } from "@angular/material/form-field";
import { MatInputModule } from "@angular/material/input";
import { MatProgressBarModule } from "@angular/material/progress-bar";
import { MatSelectModule } from "@angular/material/select";
import { MatSnackBar } from "@angular/material/snack-bar";
import { MatTabsModule } from "@angular/material/tabs";
import { RouterLink } from "@angular/router";
import type { CatalogBundle, CreatedToken, Token, TokenScope } from "../api";
import { Api, ApiError } from "../api";
import { formatAge, formatDate } from "../format";
import type { PipelineInfo } from "../pipelines";
import { pipelineSnippet, pipelineSystems } from "../pipelines";
import { prompt } from "../shared/dialogs";
import { Icon } from "../shared/icon";
import { copyText, runTask } from "../shared/tasks";

const lifetimes: readonly { readonly days: number | null; readonly label: string }[] = [
  { days: 90, label: "90 days" },
  { days: 365, label: "1 year" },
  { days: null, label: "Never" }
];

/** A token just created: the one time its secret is shown. */
@Component({
  selector: "app-new-token",
  imports: [MatButtonModule],
  template: `
    <strong>Copy the token now. It isn't shown again.</strong>
    <code class="secret">{{ created().token }}</code>
    <div class="row">
      <button mat-flat-button type="button" (click)="copy()">Copy</button>
      <button mat-button type="button" (click)="done.emit()">I've stored it</button>
    </div>
    <p class="muted">Store it as a secret named AGENT_PLUGINS_TOKEN in the pipeline, as the snippets below show.</p>
  `,
  styles: `
    p {
      margin: 0;
    }
    .secret {
      overflow-wrap: anywhere;
      font-size: 1rem;
    }
  `,
  host: { class: "notice stack", role: "status" }
})
export class NewToken {
  public readonly created = input.required<CreatedToken>();
  public readonly done = output();

  private readonly snackBar = inject(MatSnackBar);

  protected copy(): void {
    runTask(copyText(this.snackBar, this.created().token));
  }
}

/** Creates a token: a name, publish or read, and for read, optionally one bundle. */
@Component({
  selector: "app-token-form",
  imports: [MatButtonModule, MatFormFieldModule, MatInputModule, MatSelectModule, Icon],
  template: `
    <form class="row" (submit)="submit($event)">
      <mat-form-field appearance="outline" subscriptSizing="dynamic">
        <mat-label>Name</mat-label>
        <input matInput maxlength="64" placeholder="jenkins" [value]="name()" (input)="setName($event)" />
      </mat-form-field>
      <mat-form-field appearance="outline" subscriptSizing="dynamic">
        <mat-label>Can</mat-label>
        <mat-select [value]="scope()" (selectionChange)="setScope($event.value)">
          <mat-option value="publish">Publish (ap_pub_)</mat-option>
          <mat-option value="read">Read and install (ap_read_)</mat-option>
        </mat-select>
      </mat-form-field>
      @if (scope() === "read") {
        <mat-form-field appearance="outline" subscriptSizing="dynamic">
          <mat-label>Only this bundle</mat-label>
          <mat-select [value]="bundle()" (selectionChange)="bundle.set($event.value)">
            <mat-option value="">Everything the team can see</mat-option>
            @for (option of bundles(); track option.id) {
              <mat-option [value]="option.id">{{ option.name }}</mat-option>
            }
          </mat-select>
        </mat-form-field>
      }
      <mat-form-field appearance="outline" subscriptSizing="dynamic">
        <mat-label>Expires</mat-label>
        <mat-select [value]="days()" (selectionChange)="days.set($event.value)">
          @for (option of lifetimes; track option.label) {
            <mat-option [value]="option.days">{{ option.label }}</mat-option>
          }
        </mat-select>
      </mat-form-field>
      <button mat-flat-button type="submit" [disabled]="busy() || name().trim() === ''"><app-icon name="add" />Create token</button>
    </form>
  `
})
export class TokenForm {
  public readonly bundles = input.required<readonly CatalogBundle[]>();
  public readonly busy = input.required<boolean>();
  public readonly create = output<{ readonly name: string; readonly scope: TokenScope; readonly bundle?: string; readonly expiresAt?: string }>();

  protected readonly lifetimes = lifetimes;
  protected readonly name = signal("");
  protected readonly scope = signal<TokenScope>("publish");
  protected readonly bundle = signal("");
  protected readonly days = signal<number | null>(365);

  protected setName(event: Event): void {
    this.name.set(event.target instanceof HTMLInputElement ? event.target.value : "");
  }

  protected setScope(value: unknown): void {
    if (value === "publish" || value === "read") {
      this.scope.set(value);
    }
  }

  protected submit(event: SubmitEvent): void {
    event.preventDefault();
    const days = this.days();
    const bundle = this.scope() === "read" ? this.bundle() : "";
    this.create.emit({
      name: this.name().trim(),
      scope: this.scope(),
      ...(bundle === "" ? {} : { bundle }),
      ...(days === null ? {} : { expiresAt: new Date(Date.now() + days * 86_400_000).toISOString() })
    });
    this.name.set("");
  }
}

interface TokenRow {
  readonly token: Token;
  readonly title: string;
  readonly revoked: boolean;
  readonly detail: string;
}

/** The pipeline file for each CI system, filled in with the team's namespace and this marketplace. */
@Component({
  selector: "app-pipeline-snippets",
  imports: [MatButtonModule, MatTabsModule],
  template: `
    <mat-tab-group mat-stretch-tabs="false" animationDuration="0ms">
      @for (system of systems; track system.id) {
        <mat-tab [label]="system.label">
          <div class="stack tab">
            <p>
              Save as <code>{{ system.file }}</code
              >, and add the publish token as {{ system.secret }}.
            </p>
            <pre><code>{{ snippet(system) }}</code></pre>
            <div>
              <button mat-stroked-button type="button" (click)="copy(system)">Copy</button>
            </div>
          </div>
        </mat-tab>
      }
    </mat-tab-group>
  `,
  styles: `
    .tab {
      padding-top: 1rem;
    }
    p {
      margin: 0;
    }
    pre {
      margin: 0;
      overflow-x: auto;
      padding: 0.75rem 1rem;
      border: var(--border);
      border-radius: var(--radius-small);
      font-size: 0.8rem;
    }
  `
})
export class PipelineSnippets {
  public readonly namespace = input.required<string>();

  private readonly snackBar = inject(MatSnackBar);
  protected readonly systems = pipelineSystems;

  protected snippet(system: PipelineInfo): string {
    return pipelineSnippet(system.id, { namespace: this.namespace(), marketplace: location.origin });
  }

  protected copy(system: PipelineInfo): void {
    runTask(copyText(this.snackBar, this.snippet(system)));
  }
}

/** A team's CI: scoped tokens, shown once and revocable, and the pipelines that use them. */
@Component({
  selector: "app-team-ci",
  imports: [RouterLink, MatButtonModule, MatProgressBarModule, Icon, NewToken, TokenForm, PipelineSnippets],
  template: `
    <div class="page stack narrow">
      <a class="back" [routerLink]="['/teams', ns()]"><app-icon name="arrowBack" />{{ teamName() }}</a>
      <header>
        <h1>CI settings</h1>
        <p class="lead">
          Let a pipeline publish {{ teamName() }}'s skills and MCP servers from a Git repository. Pull requests are checked with no token; merges to main publish with one.
          <a routerLink="/help/ci">How it works</a>
        </p>
      </header>

      <section class="card stack" aria-labelledby="tokens-heading">
        <h2 id="tokens-heading">Tokens</h2>
        @if (created(); as token) {
          <app-new-token [created]="token" (done)="created.set(null)" />
        }
        @if (tokens.hasValue()) {
          <ul>
            @for (row of rows(); track row.token.id) {
              <li>
                <span class="grow">
                  <strong>{{ row.title }}</strong> <span class="muted">{{ row.detail }}</span>
                </span>
                <button mat-button type="button" class="danger" [hidden]="row.revoked" [disabled]="busy()" (click)="revoke(row.token)">Revoke</button>
              </li>
            } @empty {
              <li class="muted">No tokens yet.</li>
            }
          </ul>
        } @else if (problem(); as message) {
          <p class="problem">{{ message }}</p>
        }
        <app-token-form [bundles]="bundles()" [busy]="busy()" (create)="create($event)" />
        <p class="muted">Only owners create and revoke tokens. A publish token can publish to {{ ns() }} only; a read token installs what the team can see.</p>
      </section>

      <section class="card stack" aria-labelledby="pipelines-heading">
        <h2 id="pipelines-heading">Pipelines</h2>
        <app-pipeline-snippets [namespace]="ns()" />
      </section>
    </div>
  `,
  styles: `
    h2,
    p {
      margin: 0;
    }
    ul {
      list-style: none;
      margin: 0;
      padding: 0;
    }
    li {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 0.5rem;
      min-height: 2.5rem;
      border-bottom: var(--border);
    }
    .grow {
      flex: 1 1 18rem;
    }
  `
})
export class TeamCiPage {
  public readonly ns = input.required<string>();

  private readonly api = inject(Api);
  private readonly dialog = inject(MatDialog);
  private readonly snackBar = inject(MatSnackBar);

  protected readonly team = resource({ params: () => ({ ns: this.ns() }), loader: ({ params }) => this.api.team(params.ns) });
  protected readonly tokens = resource({ params: () => ({ ns: this.ns() }), loader: ({ params }) => this.api.tokens(params.ns) });
  private readonly catalog = resource({ loader: () => this.api.catalog() });
  protected readonly created = signal<CreatedToken | null>(null);
  protected readonly busy = signal(false);

  protected readonly teamName = computed(() => (this.team.hasValue() ? this.team.value().displayName : this.ns()));
  protected readonly bundles = computed(() => (this.catalog.hasValue() ? this.catalog.value().bundles.filter((bundle) => bundle.namespace === this.ns()) : []));
  protected readonly problem = computed(() => {
    const error = this.tokens.error();
    if (error === undefined) {
      return null;
    }

    const failure = ApiError.from(error);
    return failure.status === 403 ? "Only the team's owners see its tokens." : failure.message;
  });

  protected readonly rows = computed<readonly TokenRow[]>(() =>
    (this.tokens.hasValue() ? this.tokens.value() : []).map((token) => {
      const used = token.lastUsedAt === null || token.lastUsedAt === undefined ? "never used" : `used ${formatAge(token.lastUsedAt)}`;
      const ends =
        token.revokedAt !== null && token.revokedAt !== undefined
          ? `revoked ${formatDate(token.revokedAt)}`
          : token.expiresAt === null || token.expiresAt === undefined
            ? "doesn't expire"
            : `expires ${formatDate(token.expiresAt)}`;
      const scope = token.scope === "publish" ? "publish" : token.bundle === null || token.bundle === undefined ? "read" : `read ${token.bundle}`;
      return { token, revoked: (token.revokedAt ?? null) !== null, title: token.name ?? token.prefix, detail: [`${token.prefix}…`, scope, used, ends].join(" · ") };
    })
  );

  protected create(request: { readonly name: string; readonly scope: TokenScope; readonly bundle?: string; readonly expiresAt?: string }): void {
    runTask(
      this.act(async () => {
        this.created.set(await this.api.createToken({ namespace: this.ns(), ...request }));
      })
    );
  }

  protected revoke(token: Token): void {
    runTask(this.confirmRevoke(token));
  }

  private async confirmRevoke(token: Token): Promise<void> {
    const confirmed = await prompt(this.dialog, {
      title: `Revoke ${token.name ?? token.prefix}?`,
      message: "Pipelines that use it fail from their next run. Create a new token and update their secret first if they should keep working.",
      confirm: "Revoke",
      danger: true
    });
    if (confirmed !== undefined) {
      await this.act(() => this.api.revokeToken(token.id), "Revoked.");
    }
  }

  private async act(change: () => Promise<unknown>, done?: string): Promise<void> {
    this.busy.set(true);
    try {
      await change();
      if (done !== undefined) {
        this.snackBar.open(done, undefined, { duration: 4000 });
      }

      this.tokens.reload();
    } catch (error) {
      this.snackBar.open(ApiError.from(error).message, "Dismiss");
    } finally {
      this.busy.set(false);
    }
  }
}
