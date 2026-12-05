import { Component, computed, input } from "@angular/core";
import type { Transport } from "../api";
import type { Compatibility } from "../targets";
import { compatibility } from "../targets";
import { Icon } from "./icon";

/** One app's row: works, partly, or not, and why. */
@Component({
  selector: "app-works-in-row",
  imports: [Icon],
  template: `
    <app-icon [name]="row().works === 'no' ? 'close' : 'check'" />
    <span>
      {{ row().app }}
      @if (row().works === "some") {
        <span class="muted">(partly)</span>
      }
      @if (row().note; as note) {
        <span class="note">{{ note }}</span>
      }
    </span>
  `,
  styles: `
    :host {
      display: flex;
      gap: 0.4rem;
      app-icon {
        color: var(--success);
      }
    }
    :host(.no) {
      color: var(--muted);
      app-icon {
        color: var(--muted);
      }
    }
    .note {
      display: block;
      color: var(--muted);
      font: var(--mat-sys-body-small);
    }
  `,
  host: { "[class.no]": "row().works === 'no'" }
})
export class WorksInRow {
  public readonly row = input.required<Compatibility>();
}

/** Which apps get the package: the Tier 1 apps, then the rest under "More apps". */
@Component({
  selector: "app-works-in",
  imports: [WorksInRow],
  template: `
    <h2 id="works-heading">Works in</h2>
    <ul aria-labelledby="works-heading">
      @for (row of primary(); track row.app) {
        <li><app-works-in-row [row]="row" /></li>
      }
    </ul>
    <details>
      <summary>More apps</summary>
      <ul>
        @for (row of more(); track row.app) {
          <li><app-works-in-row [row]="row" /></li>
        }
      </ul>
    </details>
  `,
  styles: `
    h2 {
      margin: 0 0 0.5rem;
      font: var(--mat-sys-title-small);
    }
    ul {
      list-style: none;
      margin: 0;
      padding: 0;
      display: grid;
      gap: 0.35rem;
      font: var(--mat-sys-body-medium);
    }
    details {
      margin-top: 0.5rem;
      font: var(--mat-sys-body-medium);
      ul {
        margin-top: 0.35rem;
      }
    }
    summary {
      cursor: pointer;
      color: var(--muted);
    }
  `
})
export class WorksInList {
  public readonly hasSkills = input.required<boolean>();
  public readonly transports = input.required<readonly Transport[]>();

  private readonly rows = computed(() => compatibility(this.hasSkills(), this.transports()));
  protected readonly primary = computed(() => this.rows().filter((row) => row.tier === 1));
  protected readonly more = computed(() => this.rows().filter((row) => row.tier === 2));
}
