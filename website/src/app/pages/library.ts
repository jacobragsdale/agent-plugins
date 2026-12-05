import { Component, computed, inject, input, output, resource } from "@angular/core";
import { MatButtonModule } from "@angular/material/button";
import { MatDialog } from "@angular/material/dialog";
import { MatProgressBarModule } from "@angular/material/progress-bar";
import { MatSnackBar } from "@angular/material/snack-bar";
import { RouterLink } from "@angular/router";
import type { Bundle, MyPackage, Report, Space } from "../api";
import { Api, ApiError } from "../api";
import { formatAge } from "../format";
import { Session } from "../session";
import type { IconName } from "../shared/icon";
import { Icon } from "../shared/icon";
import { ReportList } from "../shared/report-list";
import { share, spaceWords } from "../shared/share-dialog";
import type { PackageStatus } from "../shared/status";
import { myPackageStatus } from "../shared/status";
import { runTask } from "../shared/tasks";

interface Row {
  readonly item: MyPackage;
  readonly status: PackageStatus;
  readonly icon: IconName;
  readonly updated: string;
}

interface Group {
  readonly space: Space;
  readonly label: string;
  readonly rows: readonly Row[];
  readonly bundles: readonly Bundle[];
}

const statusIcons: Readonly<Record<PackageStatus["tone"], IconName>> = { live: "check", pending: "schedule", rejected: "flag" };

function laneLabel(space: Space): string {
  switch (space.lane) {
    case "official":
      return "Official";
    case "team":
      return "Team";
    case "personal":
      return "Personal";
  }
}

/** One space: its packages with their status, and its bundles. */
@Component({
  selector: "app-space-section",
  imports: [RouterLink, MatButtonModule, Icon],
  template: `
    <div class="head">
      <h2>{{ group().space.displayName }}</h2>
      <span class="meta">{{ group().label }} · {{ group().space.visibility === "private" ? "Private" : "Public" }}</span>
      <span class="spacer"></span>
      @if (group().space.lane === "team") {
        <a mat-button [routerLink]="['/teams', group().space.namespace]"><app-icon name="group" />Team</a>
      }
      @if (group().space.lane !== "team" || group().space.role === "owner") {
        <button mat-button type="button" (click)="share.emit(group().space)"><app-icon name="share" />Who can see it</button>
      }
    </div>
    <ul class="list-box">
      @for (row of group().rows; track row.item.id) {
        <li>
          <div class="text">
            <a class="name" [routerLink]="['/p', row.item.namespace, row.item.packageId]">{{ row.item.name }}</a>
            <p class="muted">{{ row.status.detail }}</p>
          </div>
          <span class="uses muted">{{ row.item.activeUsers === 1 ? "1 using it" : row.item.activeUsers + " using it" }}</span>
          <span [class]="row.status.badge"><app-icon [name]="row.icon" />{{ row.status.label }}</span>
          <span class="when muted">{{ row.updated }}</span>
          <button mat-icon-button type="button" [attr.aria-label]="'Share ' + row.item.name" (click)="sharePackage.emit(row.item)"><app-icon name="share" /></button>
        </li>
      }
      @for (bundle of group().bundles; track bundle.id) {
        <li>
          <div class="text">
            <a class="name" [routerLink]="['/b', bundle.namespace, bundle.bundleId]"><app-icon name="layers" />{{ bundle.name }}</a>
            <p class="muted">Bundle · {{ bundle.members.length === 1 ? "1 skill" : bundle.members.length + " skills" }}</p>
          </div>
          <a mat-button [routerLink]="['/b', bundle.namespace, bundle.bundleId, 'edit']">Edit</a>
        </li>
      }
      @if (group().rows.length + group().bundles.length === 0) {
        <li class="muted">Nothing here yet. <a [routerLink]="['/publish']" [queryParams]="{ to: group().space.namespace }">Publish something here</a>.</li>
      }
    </ul>
  `,
  styles: `
    :host {
      display: grid;
      grid-template-columns: minmax(0, 1fr);
      gap: 0.5rem;
      margin-top: 1rem;
    }
    .head {
      display: flex;
      flex-wrap: wrap;
      align-items: baseline;
      gap: 0.25rem 0.75rem;
    }
    li {
      display: flex;
      align-items: center;
      gap: 0.5rem 1rem;
    }
    .text {
      flex: 1;
      min-width: 0;
      p {
        margin: 0.125rem 0 0;
        font: var(--mat-sys-body-medium);
        overflow: hidden;
        text-overflow: ellipsis;
        white-space: nowrap;
      }
    }
    .name {
      display: inline-flex;
      align-items: center;
      gap: 0.35rem;
      font-weight: 600;
      text-decoration: none;
      color: inherit;
      &:hover {
        color: var(--mat-sys-primary);
      }
    }
    .when {
      flex: 0 0 7.5rem;
      text-align: right;
      font: var(--mat-sys-body-small);
    }
    .uses {
      font: var(--mat-sys-body-small);
      white-space: nowrap;
    }
    @media (max-width: 600px) {
      li {
        flex-wrap: wrap;
      }
      .text {
        flex-basis: 100%;
      }
      .when {
        flex-basis: auto;
      }
    }
  `
})
export class SpaceSection {
  public readonly group = input.required<Group>();
  public readonly share = output<Space>();
  public readonly sharePackage = output<MyPackage>();
}

/** What you reported or told owners, and their answers. */
@Component({
  selector: "app-my-reports",
  imports: [RouterLink],
  template: `
    @if (reports().length > 0) {
      <section class="stack">
        <h2>Your reports to the admins</h2>
        <ul class="list-box">
          @for (report of reports(); track report.id) {
            <li>
              <div class="row">
                <a [routerLink]="['/p', ...report.packageId.split('/')]"
                  ><code>{{ report.packageId }}</code></a
                >
                <span class="muted">{{ age(report.createdAt) }}</span>
                <span class="spacer"></span>
                <span [class]="report.resolvedAt === null ? 'badge pending' : 'badge live'">{{ report.resolvedAt === null ? "Open" : "Answered" }}</span>
              </div>
              <p class="muted">{{ report.reason }}</p>
              @if (report.note; as note) {
                <p><strong>The answer:</strong> {{ note }}</p>
              }
            </li>
          }
        </ul>
      </section>
    }
  `,
  styles: `
    p {
      margin: 0.35rem 0 0;
      white-space: pre-line;
    }
  `
})
export class MyReports {
  public readonly reports = input.required<readonly Report[]>();

  protected age(at: string): string {
    return formatAge(at);
  }
}

/** At most this many of the caller's packages are asked for their problem reports. */
const reportedPackages = 60;

/** What the top bar counts: open problem reports to resolve, and open feedback to answer. */
@Component({
  selector: "app-waiting-for-you",
  imports: [RouterLink, ReportList],
  template: `
    @if (waiting()) {
      <section class="card stack">
        <h2>Waiting for you</h2>
        @if (openReports().length > 0) {
          <p class="muted">Problems people reported with what you publish. Fix it or take it down, then mark the report resolved; the reporter sees your note.</p>
          <app-report-list [reports]="openReports()" (changed)="resolved()" />
        }
        @if (feedbackText(); as text) {
          <p>
            {{ text }}
            @for (team of teams(); track team.namespace; let last = $last) {
              <a [routerLink]="['/teams', team.namespace]">{{ team.displayName }}</a
              >{{ last ? "." : ", " }}
            }
          </p>
        }
      </section>
    }
  `,
  styles: `
    h2,
    p {
      margin: 0;
    }
  `
})
export class WaitingForYou {
  public readonly packages = input.required<readonly MyPackage[]>();
  public readonly spaces = input.required<readonly Space[]>();

  private readonly api = inject(Api);
  private readonly session = inject(Session);

  private readonly reportsWaiting = computed(() => this.session.me()?.reportsWaiting ?? 0);
  private readonly openFeedback = computed(() => this.session.me()?.openFeedback ?? 0);
  protected readonly waiting = computed(() => this.reportsWaiting() + this.openFeedback() > 0);

  /** Each package's reports; there is no list across namespaces, so this asks only while the count says some wait. */
  private readonly reports = resource({
    params: () => (this.reportsWaiting() > 0 ? { packages: this.packages().slice(0, reportedPackages) } : undefined),
    loader: async ({ params }) => {
      // A package whose reports won't load leaves the others readable.
      const lists = await Promise.all(params.packages.map(async (item) => this.api.packageReports(item.namespace, item.packageId).catch(() => [])));
      return lists.flat().filter((report) => report.resolvedAt === null);
    }
  });
  protected readonly openReports = computed(() => (this.reports.hasValue() ? this.reports.value() : []));

  protected readonly teams = computed(() => (this.openFeedback() > 0 ? this.spaces().filter((space) => space.lane === "team") : []));
  protected readonly feedbackText = computed(() => {
    const open = this.openFeedback();
    if (open === 0) {
      return null;
    }

    const items = open === 1 ? "1 piece of feedback is open" : `${String(open)} pieces of feedback are open`;
    return this.teams().length === 0 ? `${items}. Each package's page has a Feedback tab.` : `${items}. Each package's page has a Feedback tab, and each team an inbox: `;
  });

  protected resolved(): void {
    this.reports.reload();
    runTask(this.session.refreshMe());
  }
}

@Component({
  selector: "app-library",
  imports: [RouterLink, MatButtonModule, MatProgressBarModule, Icon, SpaceSection, MyReports, WaitingForYou],
  template: `
    <div class="page stack">
      <div class="page-head">
        <h1>My Library</h1>
        <a mat-button routerLink="/bundles/new"><app-icon name="layers" />New bundle</a>
      </div>

      @if (session.state().kind === "signed-out") {
        <div class="card">
          <h2>Sign in to see your library</h2>
          <p class="muted">Open this page on your work PC; Windows signs you in automatically.</p>
        </div>
      } @else if (mine.error(); as error) {
        <p class="problem">{{ message(error) }}</p>
      } @else if (mine.isLoading()) {
        <mat-progress-bar mode="indeterminate" aria-label="Loading your library" />
      } @else {
        @if (mine.hasValue()) {
          <app-waiting-for-you [packages]="mine.value().packages" [spaces]="mine.value().spaces" />
        }
        @for (group of groups(); track group.space.namespace) {
          <app-space-section [group]="group" (share)="shareSpace($event)" (sharePackage)="sharePackage($event)" />
        }
        <app-my-reports [reports]="reports.hasValue() ? reports.value() : []" />
      }
    </div>
  `
})
export class LibraryPage {
  protected readonly session = inject(Session);
  private readonly api = inject(Api);
  private readonly dialog = inject(MatDialog);
  private readonly snackBar = inject(MatSnackBar);

  protected readonly mine = resource({ loader: () => this.api.mine() });
  protected readonly reports = resource({ loader: () => this.api.myReports() });

  protected readonly groups = computed<readonly Group[]>(() => {
    if (!this.mine.hasValue()) {
      return [];
    }

    const { spaces, packages, bundles } = this.mine.value();
    return spaces.map((space) => ({
      space,
      label: laneLabel(space),
      bundles: bundles.filter((bundle) => bundle.namespace === space.namespace),
      rows: packages
        .filter((item) => item.namespace === space.namespace)
        .map((item) => {
          const status = myPackageStatus(item);
          return { item, status, icon: statusIcons[status.tone], updated: formatAge(item.updatedAt) };
        })
    }));
  });

  protected shareSpace(space: Space): void {
    runTask(this.editSharing(space));
  }

  protected sharePackage(item: MyPackage): void {
    runTask(this.editPackageSharing(item));
  }

  private async editPackageSharing(item: MyPackage): Promise<void> {
    const space = this.mine.hasValue() ? this.mine.value().spaces.find((candidate) => candidate.namespace === item.namespace) : undefined;
    const words = spaceWords(this.session.me(), item.namespace, space?.displayName ?? item.namespace);
    if (await share(this.dialog, { namespace: item.namespace, id: item.packageId, label: item.name, ...words })) {
      this.snackBar.open("Sharing saved.", undefined, { duration: 4000 });
      this.mine.reload();
    }
  }

  private async editSharing(space: Space): Promise<void> {
    const words = spaceWords(this.session.me(), space.namespace, space.displayName);
    if (await share(this.dialog, { namespace: space.namespace, label: `everything in ${words.spaceName}`, ...words })) {
      this.snackBar.open("Saved. A package's own setting still wins over its team's.", undefined, { duration: 5000 });
      this.mine.reload();
    }
  }

  protected message(error: unknown): string {
    return ApiError.from(error).message;
  }
}
