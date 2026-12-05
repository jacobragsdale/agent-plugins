import { Component, computed, inject, input, linkedSignal, output, resource } from "@angular/core";
import { MatButtonModule } from "@angular/material/button";
import { MatFormFieldModule } from "@angular/material/form-field";
import { MatInputModule } from "@angular/material/input";
import { MatProgressBarModule } from "@angular/material/progress-bar";
import { MatSelectModule } from "@angular/material/select";
import { MatSlideToggleModule } from "@angular/material/slide-toggle";
import { Router, RouterLink } from "@angular/router";
import type { CatalogPackage } from "../api";
import { Api, ApiError } from "../api";
import type { CatalogQuery, Facet, Section } from "../catalog";
import { catalogParams, parseCatalogQuery, searchPackages, tagFacets, teamFacets } from "../catalog";
import { Session } from "../session";
import { Icon } from "../shared/icon";
import { PackageCard } from "../shared/package-card";
import { runTask } from "../shared/tasks";

const pageSize = 60;

interface SectionWords {
  readonly title: string;
  readonly one: string;
  readonly many: string;
  readonly lead: string;
  readonly publish: readonly string[];
}

const sections: Readonly<Record<Section, SectionWords>> = {
  skill: { title: "Skills", one: "skill", many: "skills", lead: "A skill teaches an assistant one job, like turning rough notes into a standup update.", publish: ["/publish"] },
  mcp: {
    title: "MCP Servers",
    one: "MCP server",
    many: "MCP servers",
    lead: "An MCP server lets an assistant use a tool or service: look something up, open a ticket, query a database.",
    publish: ["/publish/mcp"]
  }
};

/** The matching packages, 60 at a time, or what to do when nothing matches. */
@Component({
  selector: "app-catalog-results",
  imports: [RouterLink, MatButtonModule, PackageCard],
  template: `
    <p class="visually-hidden" aria-live="polite">{{ summary() }}</p>
    <div class="grid">
      @for (item of shown(); track item.id) {
        <app-package-card [item]="item" />
      }
    </div>
    <button mat-stroked-button type="button" class="more" [hidden]="shown().length >= results().length" (click)="limit.set(limit() + pageSize)">
      Show more ({{ results().length - shown().length }} left)
    </button>
    <div class="muted empty" [hidden]="results().length > 0">
      <p>Nothing matches.</p>
      <p class="row">
        <a mat-button [routerLink]="clearLink()" [hidden]="!filtered()">Clear the filters</a>
        <a mat-button [routerLink]="words().publish">Publish the one you were looking for</a>
      </p>
    </div>
  `,
  styles: `
    :host {
      display: grid;
      gap: 1rem;
    }
    .more {
      justify-self: center;
    }
    .empty p {
      margin: 0;
    }
  `
})
export class CatalogResults {
  public readonly results = input.required<readonly CatalogPackage[]>();
  public readonly filtered = input.required<boolean>();
  public readonly words = input.required<SectionWords>();
  public readonly clearLink = input.required<readonly string[]>();

  protected readonly pageSize = pageSize;
  /** Back to the first page whenever the results change. */
  protected readonly limit = linkedSignal({ source: () => this.results(), computation: () => pageSize });
  protected readonly shown = computed(() => this.results().slice(0, this.limit()));
  protected readonly summary = computed(() => {
    const count = this.results().length;
    return `${String(count)} ${count === 1 ? this.words().one : this.words().many}`;
  });
}

/** The selects and toggles that narrow a section: transport (MCP only), team, sort, installed, deprecated. */
@Component({
  selector: "app-catalog-filters",
  imports: [MatFormFieldModule, MatSelectModule, MatSlideToggleModule],
  template: `
    @if (section() === "mcp") {
      <mat-form-field appearance="outline" subscriptSizing="dynamic" class="narrow">
        <mat-select aria-label="Transport" [value]="query().transport ?? ''" (selectionChange)="changed.emit({ transport: $event.value === '' ? null : $event.value })">
          <mat-option value="">Any transport</mat-option>
          <mat-option value="streamable-http">Remote (streamable-http)</mat-option>
          <mat-option value="sse">Remote (sse)</mat-option>
          <mat-option value="stdio">Runs on the PC (stdio)</mat-option>
        </mat-select>
      </mat-form-field>
    }
    @if (teams().length > 1) {
      <mat-form-field appearance="outline" subscriptSizing="dynamic" class="narrow">
        <mat-select aria-label="Team or publisher" [value]="query().team ?? ''" (selectionChange)="changed.emit({ team: $event.value === '' ? null : $event.value })">
          <mat-option value="">Every team</mat-option>
          @for (team of teams(); track team.value) {
            <mat-option [value]="team.value">{{ team.label }} ({{ team.count }})</mat-option>
          }
        </mat-select>
      </mat-form-field>
    }
    <mat-form-field appearance="outline" subscriptSizing="dynamic" class="narrow">
      <mat-select aria-label="Sort" [value]="query().sort" (selectionChange)="changed.emit({ sort: $event.value })">
        <mat-option value="popular">Most used</mat-option>
        <mat-option value="updated">Recently updated</mat-option>
        <mat-option value="name">Name</mat-option>
      </mat-select>
    </mat-form-field>
    @if (showInstalled()) {
      <mat-slide-toggle [checked]="query().installed" (change)="changed.emit({ installed: $event.checked })">Installed on my PC</mat-slide-toggle>
    }
    <mat-slide-toggle [checked]="query().deprecated" (change)="changed.emit({ deprecated: $event.checked })">Show deprecated</mat-slide-toggle>
  `,
  styles: `
    :host {
      display: contents;
    }
    .narrow {
      flex: 0 1 13rem;
    }
  `
})
export class CatalogFilters {
  public readonly section = input.required<Section>();
  public readonly query = input.required<CatalogQuery>();
  public readonly teams = input.required<readonly Facet[]>();
  public readonly showInstalled = input.required<boolean>();
  public readonly changed = output<Partial<CatalogQuery>>();
}

/** The most used tags as toggles; choosing one again clears it. */
@Component({
  selector: "app-tag-chips",
  template: `
    @if (tags().length > 0) {
      <div class="row tags" role="group" aria-label="Tags">
        @for (tag of tags(); track tag.value) {
          <button type="button" class="tag" [class.on]="selected() === tag.value" [attr.aria-pressed]="selected() === tag.value" (click)="toggled.emit(tag.value)">
            {{ tag.label }}
          </button>
        }
      </div>
    }
  `,
  styles: `
    .tags {
      gap: 0.4rem;
    }
    .tag {
      border: var(--border);
      border-radius: 999px;
      padding: 0.15rem 0.65rem;
      background: none;
      color: inherit;
      font: var(--mat-sys-label-medium);
      cursor: pointer;
      &.on {
        border-color: var(--mat-sys-primary);
        background: var(--mat-sys-primary-container);
        color: var(--mat-sys-on-primary-container);
      }
    }
  `
})
export class TagChips {
  public readonly tags = input.required<readonly Facet[]>();
  public readonly selected = input.required<string | null>();
  public readonly toggled = output<string>();
}

/** Skills or MCP Servers: search and filters over the catalog, kept in the query string. */
@Component({
  selector: "app-catalog",
  imports: [MatFormFieldModule, MatInputModule, MatProgressBarModule, Icon, CatalogResults, CatalogFilters, TagChips],
  template: `
    <div class="page stack">
      <div class="page-head">
        <div>
          <h1>
            {{ words().title }} <span class="count">{{ results().length }}</span>
          </h1>
          <p class="lead">{{ words().lead }}</p>
        </div>
      </div>

      <div class="filters">
        <mat-form-field appearance="outline" subscriptSizing="dynamic" class="search">
          <app-icon matPrefix name="search" class="prefix" />
          <input matInput type="search" [attr.aria-label]="'Search ' + words().many" [placeholder]="'Search ' + words().many" [value]="text()" (input)="setText($event)" />
        </mat-form-field>
        <app-catalog-filters [section]="section()" [query]="query()" [teams]="teams()" [showInstalled]="installedIds() !== null" (changed)="go($event)" />
      </div>
      <app-tag-chips [tags]="tags()" [selected]="query().tag" (toggled)="toggleTag($event)" />

      @if (catalog.hasValue()) {
        <app-catalog-results [results]="results()" [filtered]="filtered()" [words]="words()" [clearLink]="[path()]" />
      } @else if (catalog.error(); as error) {
        <p class="problem">{{ message(error) }}</p>
      } @else {
        <mat-progress-bar mode="indeterminate" aria-label="Loading" />
      }
    </div>
  `,
  styles: `
    h1 {
      margin: 0;
    }
    .count {
      margin-left: 0.25rem;
      color: var(--muted);
      font-weight: 400;
    }
    .filters {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 0.75rem;
    }
    .search {
      flex: 0 1 26rem;
    }
    .prefix {
      margin: 0 0.25rem 0 0.75rem;
      color: var(--muted);
    }
  `
})
export class CatalogPage {
  /** From the route: which section this is. */
  public readonly section = input.required<Section>();
  // The filters live in the query string, so Back and shared links keep them.
  public readonly q = input<string>();
  public readonly transport = input<string>();
  public readonly tag = input<string>();
  public readonly team = input<string>();
  public readonly sort = input<string>();
  public readonly installed = input<string>();
  public readonly deprecated = input<string>();

  private readonly api = inject(Api);
  private readonly router = inject(Router);
  private readonly session = inject(Session);

  protected readonly words = computed(() => sections[this.section()]);
  protected readonly path = computed(() => (this.section() === "mcp" ? "/mcp" : "/skills"));
  protected readonly query = computed(() =>
    parseCatalogQuery({ q: this.q(), transport: this.transport(), tag: this.tag(), team: this.team(), sort: this.sort(), installed: this.installed(), deprecated: this.deprecated() })
  );
  /** What's typed, ahead of the URL catching up. */
  protected readonly text = linkedSignal(() => this.query().q);

  protected readonly catalog = resource({ loader: () => this.api.catalog() });
  private readonly packages = computed(() => (this.catalog.hasValue() ? this.catalog.value().packages : []));
  /** What the caller's desktop app last reported installed; null when there is no app to ask. */
  protected readonly installedIds = computed(() => this.session.me()?.app?.installed ?? null);
  protected readonly teams = computed(() => teamFacets(this.packages(), this.section()));
  protected readonly tags = computed(() => tagFacets(this.packages(), this.section()));
  protected readonly results = computed(() => searchPackages(this.packages(), this.section(), { ...this.query(), q: this.text() }, this.installedIds()));
  protected readonly filtered = computed(() => {
    const query = this.query();
    return this.text().trim() !== "" || query.transport !== null || query.tag !== null || query.team !== null || query.installed || query.deprecated;
  });

  protected setText(event: Event): void {
    if (event.target instanceof HTMLInputElement) {
      this.text.set(event.target.value);
      this.go({ q: event.target.value });
    }
  }

  protected toggleTag(tag: string): void {
    this.go({ tag: this.query().tag === tag ? null : tag });
  }

  /** Changes the filters in the URL, replacing the history entry so Back leaves the page. */
  protected go(change: Partial<CatalogQuery>): void {
    // Whatever is read back from the URL goes through parseCatalogQuery, so a bad value falls back to the default.
    runTask(this.router.navigate([], { queryParams: catalogParams({ ...this.query(), q: this.text(), ...change }), replaceUrl: true }));
  }

  protected message(error: unknown): string {
    return ApiError.from(error).message;
  }
}
