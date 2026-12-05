import { Component, computed, inject, input, linkedSignal, resource } from "@angular/core";
import { MatButtonModule } from "@angular/material/button";
import { MatFormFieldModule } from "@angular/material/form-field";
import { MatInputModule } from "@angular/material/input";
import { MatProgressBarModule } from "@angular/material/progress-bar";
import { Router, RouterLink } from "@angular/router";
import { Api, ApiError } from "../api";
import { recommended, searchBundles } from "../catalog";
import { BundleCard, StarterKit } from "../shared/bundle-card";
import { Icon } from "../shared/icon";
import { runTask } from "../shared/tasks";

/** Every bundle the caller can see, starter kits first, in one place rather than under a filter. */
@Component({
  selector: "app-bundles",
  imports: [RouterLink, MatButtonModule, MatFormFieldModule, MatInputModule, MatProgressBarModule, Icon, BundleCard, StarterKit],
  template: `
    <div class="page stack">
      <div class="page-head">
        <div>
          <h1>Bundles</h1>
          <p class="lead">A bundle is a starter kit: skills and MCP servers, from any team, that install together. Each still installs on its own.</p>
        </div>
        <a mat-stroked-button routerLink="/bundles/new"><app-icon name="layers" />New bundle</a>
      </div>

      @if (catalog.hasValue()) {
        @for (kit of kits(); track kit.bundle.id) {
          <app-starter-kit [bundle]="kit.bundle" [heading]="kit.heading" />
        }
        <mat-form-field appearance="outline" subscriptSizing="dynamic" class="search">
          <app-icon matPrefix name="search" class="prefix" />
          <input matInput type="search" aria-label="Search bundles" placeholder="Search bundles" [value]="text()" (input)="setText($event)" />
        </mat-form-field>
        <div class="grid">
          @for (bundle of results(); track bundle.id) {
            <app-bundle-card [bundle]="bundle" />
          } @empty {
            <p class="muted">No bundles match.</p>
          }
        </div>
      } @else if (catalog.error(); as error) {
        <p class="problem">{{ message(error) }}</p>
      } @else {
        <mat-progress-bar mode="indeterminate" aria-label="Loading bundles" />
      }
    </div>
  `,
  styles: `
    h1 {
      margin: 0;
    }
    .search {
      max-width: 26rem;
    }
    .prefix {
      margin: 0 0.25rem 0 0.75rem;
      color: var(--muted);
    }
  `
})
export class BundlesPage {
  public readonly q = input<string>();

  private readonly api = inject(Api);
  private readonly router = inject(Router);

  protected readonly text = linkedSignal(() => this.q() ?? "");
  protected readonly catalog = resource({ loader: () => this.api.catalog() });
  protected readonly kits = computed(() => (this.catalog.hasValue() ? recommended(this.catalog.value()) : []));
  protected readonly results = computed(() => (this.catalog.hasValue() ? searchBundles(this.catalog.value().bundles, this.text()).toSorted((left, right) => left.name.localeCompare(right.name)) : []));

  protected setText(event: Event): void {
    if (event.target instanceof HTMLInputElement) {
      this.text.set(event.target.value);
      runTask(this.router.navigate([], { queryParams: { q: event.target.value.length > 0 ? event.target.value : null }, replaceUrl: true }));
    }
  }

  protected message(error: unknown): string {
    return ApiError.from(error).message;
  }
}
