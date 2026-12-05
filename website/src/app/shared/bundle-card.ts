import { Component, computed, input } from "@angular/core";
import { RouterLink } from "@angular/router";
import type { CatalogBundle } from "../api";
import { byline, compositionText, laneOf } from "../catalog";
import { AccessBadge } from "./access-badge";
import { Icon } from "./icon";
import { InstallButton } from "./install-button";
import { LaneBadge } from "./lane-badge";

/** A bundle in a grid: what it holds in one line, installable from here or its page. */
@Component({
  selector: "app-bundle-card",
  imports: [RouterLink, AccessBadge, Icon, InstallButton, LaneBadge],
  template: `
    <div class="head">
      <h3>
        <a class="name" [routerLink]="link()"><app-icon name="layers" />{{ bundle().name }}</a>
      </h3>
      <app-access-badge [restricted]="bundle().restricted" [sharedWithYou]="bundle().sharedWithYou" />
    </div>
    @if (bundle().description.length > 0) {
      <p class="description">{{ bundle().description }}</p>
    }
    <div class="foot">
      <div class="meta">
        <app-lane-badge [lane]="lane()" [publisher]="publisher()" />
        <span>· {{ composition() }}</span>
      </div>
      <app-install-button class="install" [target]="bundle().id" [covers]="bundle().members" label="Install all" [compact]="true" />
    </div>
  `,
  styles: `
    :host {
      position: relative;
      display: grid;
      align-content: space-between;
      gap: 0.375rem;
      padding: 1rem 1.125rem;
      background: var(--card);
      border: var(--border);
      border-radius: var(--radius);
      &:hover,
      &:focus-within {
        border-color: var(--mat-sys-outline);
      }
    }
    :host(.featured) {
      border-color: var(--mat-sys-primary);
    }
    .head {
      display: flex;
      align-items: baseline;
      justify-content: space-between;
      gap: 0.5rem;
    }
    .name {
      display: inline-flex;
      align-items: center;
      gap: 0.4rem;
      color: inherit;
      text-decoration: none;
      app-icon {
        color: var(--muted);
      }
      &::after {
        content: "";
        position: absolute;
        inset: 0;
        border-radius: inherit;
      }
      &:focus-visible {
        outline: none;
      }
    }
    :host:has(.name:focus-visible) {
      outline: 2px solid var(--mat-sys-primary);
      outline-offset: 2px;
    }
    .description {
      margin: 0;
      color: var(--muted);
      font: var(--mat-sys-body-medium);
    }
    .foot {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 0.5rem;
      min-height: 36px;
    }
    .install {
      position: relative;
      z-index: 1;
    }
  `
})
export class BundleCard {
  public readonly bundle = input.required<CatalogBundle>();

  protected readonly link = computed(() => ["/b", this.bundle().namespace, this.bundle().bundleId]);
  protected readonly lane = computed(() => laneOf(this.bundle()));
  protected readonly publisher = computed(() => byline(this.bundle()));
  protected readonly composition = computed(() => compositionText(this.bundle().composition));
}

/** A team's starter kit, recommended at the top of the page for its members. */
@Component({
  selector: "app-starter-kit",
  imports: [RouterLink, Icon, InstallButton],
  template: `
    <div class="text">
      <p class="eyebrow">{{ heading() }}</p>
      <h2>
        <a [routerLink]="['/b', bundle().namespace, bundle().bundleId]"><app-icon name="layers" />{{ bundle().name }}</a>
      </h2>
      <p class="muted">{{ line() }}</p>
    </div>
    <app-install-button [target]="bundle().id" [covers]="bundle().members" label="Install all" />
  `,
  styles: `
    :host {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      justify-content: space-between;
      gap: 1rem;
      padding: 1rem 1.25rem;
      border: 1px solid var(--mat-sys-primary);
      border-radius: var(--radius);
      background: var(--card);
    }
    .text {
      display: grid;
      gap: 0.25rem;
    }
    .eyebrow {
      margin: 0;
      font: var(--mat-sys-label-large);
      color: var(--mat-sys-primary);
    }
    h2 {
      margin: 0;
      a {
        display: inline-flex;
        align-items: center;
        gap: 0.4rem;
        color: inherit;
        text-decoration: none;
      }
    }
    p {
      margin: 0;
    }
  `,
  host: { role: "region", "[attr.aria-label]": "heading()" }
})
export class StarterKit {
  public readonly bundle = input.required<CatalogBundle>();
  /** "Recommended for Data Team", or the onboarding bundle's welcome. */
  public readonly heading = input.required<string>();

  protected readonly line = computed(() => [compositionText(this.bundle().composition), this.bundle().description].filter((part) => part.length > 0).join(" · "));
}
