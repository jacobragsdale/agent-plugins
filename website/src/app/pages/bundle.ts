import { Component, computed, inject, input, resource } from "@angular/core";
import { MatButtonModule } from "@angular/material/button";
import { MatDialog } from "@angular/material/dialog";
import { MatProgressBarModule } from "@angular/material/progress-bar";
import { MatSnackBar } from "@angular/material/snack-bar";
import { RouterLink } from "@angular/router";
import type { CatalogPackage } from "../api";
import { Api, ApiError, coworkExportUrl } from "../api";
import { byline, compositionText, countComposition, kindLabel, laneOf } from "../catalog";
import { Session } from "../session";
import { AccessBadge } from "../shared/access-badge";
import { Icon } from "../shared/icon";
import { InstallButton } from "../shared/install-button";
import { LaneBadge } from "../shared/lane-badge";
import { share, spaceWords } from "../shared/share-dialog";
import { runTask } from "../shared/tasks";
import { trustCopy } from "../trust";

interface MemberRow {
  readonly item: CatalogPackage;
  /** "MCP server · Internal service". */
  readonly detail: string;
}

/** A bundle's members, one line each: what it is and where it goes, without repeating every card. */
@Component({
  selector: "app-bundle-members-list",
  imports: [RouterLink, InstallButton],
  template: `
    <ul class="list-box">
      @for (row of rows(); track row.item.id) {
        <li>
          <div class="text">
            <a [routerLink]="['/p', row.item.namespace, row.item.packageId]">{{ row.item.name }}</a>
            <span class="muted">{{ row.detail }}</span>
          </div>
          <app-install-button [target]="row.item.id" label="Install" [compact]="true" />
        </li>
      }
      @if (hidden() > 0) {
        <li class="muted">{{ hidden() === 1 ? "1 more item isn't" : hidden() + " more items aren't" }} shared with you. Ask the bundle's team for access.</li>
      }
    </ul>
  `,
  styles: `
    li {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 0.75rem;
    }
    .text {
      display: grid;
      gap: 0.125rem;
      a {
        font-weight: 600;
        color: inherit;
        text-decoration: none;
        &:hover {
          color: var(--mat-sys-primary);
        }
      }
      span {
        font: var(--mat-sys-body-small);
      }
    }
  `
})
export class BundleMembersList {
  public readonly members = input.required<readonly CatalogPackage[]>();
  public readonly hidden = input.required<number>();

  protected readonly rows = computed<readonly MemberRow[]>(() =>
    this.members().map((item) => ({ item, detail: [kindLabel(item), trustCopy(item.trustTier, item.mcpServers)?.label ?? null].filter((part) => part !== null).join(" · ") }))
  );
}

/** A bundle: skills and MCP servers someone grouped so they install together, each still installable on its own. */
@Component({
  selector: "app-bundle",
  imports: [RouterLink, MatButtonModule, MatProgressBarModule, AccessBadge, Icon, InstallButton, LaneBadge, BundleMembersList],
  template: `
    <div class="page stack">
      <a class="back" routerLink="/bundles"><app-icon name="arrowBack" />All bundles</a>
      @if (bundle.hasValue()) {
        @let current = bundle.value();
        <header class="stack tight">
          <h1>{{ current.name }}</h1>
          <div class="meta">
            <app-lane-badge [lane]="lane()" [publisher]="publisher()" />
            <span>· {{ composition() }}</span>
            <app-access-badge [restricted]="current.effective === 'private'" [showPublic]="current.owned" />
          </div>
          @if (current.description.length > 0) {
            <p class="lead">{{ current.description }}</p>
          }
        </header>

        <div class="row">
          <app-install-button [target]="current.id" [covers]="current.members" label="Install all" />
          <a mat-stroked-button [href]="exportUrl()" download><app-icon name="download" />Export for Claude Cowork (.zip)</a>
          @if (current.owned) {
            <span class="spacer"></span>
            <a mat-button [routerLink]="['/b', current.namespace, current.bundleId, 'edit']"><app-icon name="edit" />Edit</a>
            <button mat-button type="button" (click)="openShare()"><app-icon name="share" />Share</button>
          }
        </div>

        <h2>In this bundle</h2>
        <app-bundle-members-list [members]="members()" [hidden]="hidden()" />
      } @else if (bundle.error(); as error) {
        <div class="card">
          <h1>{{ status(error) === 404 ? "Not found" : status(error) === 403 ? "You don't have access" : "Couldn't load this bundle" }}</h1>
          <p class="muted">{{ status(error) === 404 ? "This bundle doesn't exist, was deleted, or isn't shared with you." : status(error) === 403 ? requestAccess() : message(error) }}</p>
          <a mat-stroked-button routerLink="/bundles">All bundles</a>
        </div>
      } @else {
        <mat-progress-bar mode="indeterminate" aria-label="Loading" />
      }
    </div>
  `,
  styles: `
    .tight {
      gap: 0.5rem;
    }
    .lead {
      margin: 0;
    }
    h2 {
      margin: 0.5rem 0 0;
    }
  `
})
export class BundlePage {
  public readonly ns = input.required<string>();
  public readonly id = input.required<string>();

  private readonly api = inject(Api);
  private readonly session = inject(Session);
  private readonly dialog = inject(MatDialog);
  private readonly snackBar = inject(MatSnackBar);

  protected readonly bundle = resource({ params: () => ({ ns: this.ns(), id: this.id() }), loader: ({ params }) => this.api.bundle(params.ns, params.id) });
  protected readonly catalog = resource({ loader: () => this.api.catalog() });

  private readonly packages = computed(() => (this.catalog.hasValue() ? this.catalog.value().packages : []));
  private readonly entry = computed(() => (this.catalog.hasValue() ? (this.catalog.value().bundles.find((bundle) => bundle.id === `${this.ns()}/${this.id()}`) ?? null) : null));

  /** Members in the bundle's order, with the catalog's details for each. */
  protected readonly members = computed<readonly CatalogPackage[]>(() =>
    this.bundle.hasValue() ? this.bundle.value().members.flatMap((id) => this.packages().find((item) => item.id === id) ?? []) : []
  );
  /** Members the caller can't see: the server's count, plus any the catalog doesn't list. */
  protected readonly hidden = computed(() => (this.bundle.hasValue() ? this.bundle.value().hiddenMembers + this.bundle.value().members.length - this.members().length : 0));
  protected readonly composition = computed(() => compositionText(this.entry()?.composition ?? countComposition(this.bundle.hasValue() ? this.bundle.value().members : [], this.packages())));
  protected readonly lane = computed(() => laneOf({ namespace: this.ns(), teamName: this.entry()?.teamName ?? this.team() }));
  protected readonly publisher = computed(() =>
    byline({ namespace: this.ns(), teamName: this.entry()?.teamName ?? this.team(), publisher: this.bundle.hasValue() ? this.bundle.value().publisher : undefined })
  );
  protected readonly exportUrl = computed(() => coworkExportUrl("bundle", this.ns(), this.id()));

  private readonly team = computed(() => this.session.me()?.teams.find((team) => team.namespace === this.ns())?.displayName ?? null);

  protected readonly requestAccess = computed(() => `It's private to ${this.entry()?.teamName ?? this.ns()}. Ask one of its owners to share it with you.`);

  protected status(error: unknown): number {
    return ApiError.from(error).status;
  }

  protected message(error: unknown): string {
    return ApiError.from(error).message;
  }

  protected openShare(): void {
    runTask(this.editSharing());
  }

  private async editSharing(): Promise<void> {
    if (!this.bundle.hasValue()) {
      return;
    }

    const bundle = this.bundle.value();
    const words = spaceWords(this.session.me(), bundle.namespace, bundle.publisher.displayName);
    if (await share(this.dialog, { namespace: bundle.namespace, id: bundle.bundleId, label: bundle.name, ...words })) {
      this.snackBar.open("Sharing saved. To let them install the team's own items too, edit the bundle and grant access.", undefined, { duration: 6000 });
      this.bundle.reload();
    }
  }
}
