import { Component, computed, input } from "@angular/core";
import { RouterLink } from "@angular/router";
import type { CatalogPackage } from "../api";
import { byline, kindLabel, laneOf, transportsOf } from "../catalog";
import { compatibilityNote } from "../targets";
import { trustCopy } from "../trust";
import { AccessBadge } from "./access-badge";
import { InstallButton } from "./install-button";
import { LaneBadge } from "./lane-badge";

/** A Skill or MCP Server in a grid: what it is, who publishes it, and how risky its server is. */
@Component({
  selector: "app-package-card",
  imports: [RouterLink, AccessBadge, InstallButton, LaneBadge],
  template: `
    <div class="head">
      <h3>
        <a class="name" [routerLink]="link()">{{ item().name }}</a>
      </h3>
      <app-access-badge [restricted]="item().restricted" [sharedWithYou]="item().sharedWithYou" />
    </div>
    <p class="description">{{ item().description }}</p>
    <div class="foot">
      <div class="meta">
        <app-lane-badge [lane]="lane()" [publisher]="publisher()" />
        @if (item().activeUsers > 0) {
          <span>· {{ item().activeUsers }} using it</span>
        }
        @for (badge of badges(); track badge.label) {
          <span [class]="badge.badge" [title]="badge.title">{{ badge.label }}</span>
        }
      </div>
      @if (installable()) {
        <app-install-button class="install" [target]="item().id" label="Install" [compact]="true" />
      }
    </div>
  `,
  styles: `
    :host {
      position: relative;
      display: grid;
      grid-template-rows: auto 1fr auto;
      gap: 0.375rem;
      padding: 1rem 1.125rem;
      background: var(--card);
      border: var(--border);
      border-radius: var(--radius);
      transition: border-color 120ms;
      &:hover,
      &:focus-within {
        border-color: var(--mat-sys-outline);
      }
    }
    .head {
      display: flex;
      align-items: baseline;
      justify-content: space-between;
      gap: 0.5rem;
    }
    /* The name's link covers the card, so the whole card opens it; the install button sits above it. */
    .name {
      color: inherit;
      text-decoration: none;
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
      display: -webkit-box;
      -webkit-line-clamp: 2;
      -webkit-box-orient: vertical;
      overflow: hidden;
    }
    .foot {
      display: flex;
      align-items: center;
      justify-content: space-between;
      gap: 0.5rem;
      min-height: 36px;
      margin-top: 0.375rem;
    }
    .install {
      position: relative;
      z-index: 1;
    }
  `
})
export class PackageCard {
  public readonly item = input.required<CatalogPackage>();
  public readonly install = input(true);

  protected readonly link = computed(() => ["/p", this.item().namespace, this.item().packageId]);
  protected readonly lane = computed(() => laneOf(this.item()));
  protected readonly publisher = computed(() => byline(this.item()));
  protected readonly installable = computed(() => this.install() && (this.item().deprecated ?? null) === null);

  /** Its kind (unless it's just a skill), its server's trust tier, deprecation, and a Tier 1 app that can't use it. */
  protected readonly badges = computed<readonly { readonly label: string; readonly badge: string; readonly title: string }[]>(() => {
    const item = this.item();
    const trust = trustCopy(item.trustTier, item.mcpServers);
    const note = compatibilityNote(item.kind !== "mcp", transportsOf(item));
    return [
      ...(item.kind === "skill" ? [] : [{ label: kindLabel(item), badge: "badge", title: "Lets the assistant use a tool or service" }]),
      ...(item.hasScripts ? [{ label: "Includes scripts", badge: "badge", title: "Contains script files that an assistant may run locally" }] : []),
      ...(trust === null ? [] : [{ label: trust.label, badge: trust.badge, title: trust.summary }]),
      ...((item.deprecated ?? null) === null ? [] : [{ label: "Deprecated", badge: "badge pending", title: item.deprecated?.message ?? "Its publisher recommends something else." }]),
      ...(note === null ? [] : [{ label: note, badge: "badge", title: note }])
    ];
  });
}
