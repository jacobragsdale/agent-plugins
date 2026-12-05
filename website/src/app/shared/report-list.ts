import { Component, computed, inject, input, output } from "@angular/core";
import { MatButtonModule } from "@angular/material/button";
import { MatDialog } from "@angular/material/dialog";
import { MatSnackBar } from "@angular/material/snack-bar";
import { RouterLink } from "@angular/router";
import type { Report } from "../api";
import { Api, ApiError } from "../api";
import { formatAge } from "../format";
import { prompt } from "./dialogs";
import { Icon } from "./icon";
import { runTask } from "./tasks";

interface ReportRow {
  readonly report: Report;
  readonly link: readonly string[];
  readonly age: string;
}

/** Problem reports for a package's publishers or the admins: read each, then mark it resolved with a note the reporter sees. */
@Component({
  selector: "app-report-list",
  imports: [RouterLink, MatButtonModule, Icon],
  template: `
    @for (row of rows(); track row.report.id) {
      <article class="card" [class.resolved]="row.report.resolvedAt !== null">
        <div class="row">
          @if (showPackage()) {
            <a [routerLink]="row.link"
              ><code>{{ row.report.packageId }}</code></a
            >
          }
          <span class="muted">from {{ row.report.account }} · {{ row.age }}</span>
          <span class="spacer"></span>
          @if (row.report.resolvedBy; as resolvedBy) {
            <span class="badge live">Resolved by {{ resolvedBy }}</span>
          } @else {
            <button mat-stroked-button type="button" (click)="resolve(row.report)"><app-icon name="check" />Mark resolved</button>
          }
        </div>
        <p class="reason">{{ row.report.reason }}</p>
        @if (row.report.note; as note) {
          <p class="muted"><strong>Answer:</strong> {{ note }}</p>
        }
      </article>
    } @empty {
      <p class="muted">{{ empty() }}</p>
    }
  `,
  styles: `
    :host {
      display: grid;
      gap: 1rem;
    }
    p {
      margin: 0;
    }
    article p {
      margin: 0.75rem 0 0;
    }
    .reason {
      white-space: pre-line;
      overflow-wrap: anywhere;
    }
    .resolved {
      opacity: 0.7;
    }
  `
})
export class ReportList {
  public readonly reports = input.required<readonly Report[]>();
  /** Lists across packages name the package of each report. */
  public readonly showPackage = input(true);
  public readonly empty = input("No reports.");
  /** A report was resolved. */
  public readonly changed = output();

  private readonly api = inject(Api);
  private readonly dialog = inject(MatDialog);
  private readonly snackBar = inject(MatSnackBar);

  protected readonly rows = computed<readonly ReportRow[]>(() => this.reports().map((report) => ({ report, link: ["/p", ...report.packageId.split("/")], age: formatAge(report.createdAt) })));

  protected resolve(report: Report): void {
    runTask(this.markResolved(report));
  }

  private async markResolved(report: Report): Promise<void> {
    const note = await prompt(this.dialog, {
      title: "Mark this resolved?",
      message: `${report.account} sees that it's resolved, with your note if you write one.`,
      confirm: "Mark resolved",
      field: { label: "Note (optional)", hint: "What was done about it, or why nothing needs to be.", required: false }
    });
    if (note === undefined) {
      return;
    }

    try {
      await this.api.resolveReport(report.id, note);
    } catch (error) {
      this.snackBar.open(ApiError.from(error).message, "Dismiss");
    } finally {
      this.changed.emit();
    }
  }
}
