import { Component, computed, inject, input, linkedSignal, resource, signal } from "@angular/core";
import { MatButtonModule } from "@angular/material/button";
import { MatDialog } from "@angular/material/dialog";
import { MatProgressBarModule } from "@angular/material/progress-bar";
import { MatSnackBar } from "@angular/material/snack-bar";
import { Router, RouterLink } from "@angular/router";
import type { FeedbackPage, FeedbackStatus, GroupBinding, Member, Team } from "../api";
import { Api, ApiError } from "../api";
import { Session } from "../session";
import { prompt } from "../shared/dialogs";
import type { InboxItem } from "../shared/feedback-inbox";
import { FeedbackInbox } from "../shared/feedback-inbox";
import { Icon } from "../shared/icon";
import type { Picked } from "../shared/people-picker";
import { share } from "../shared/share-dialog";
import { runTask } from "../shared/tasks";
import type { RoleChange } from "./team-parts";
import { roleLabels, TeamGroups, TeamMembers, TeamStarterKit } from "./team-parts";

/** Feedback on every package the team publishes, for its publishers: one status at a time, newest first, a page at a time. */
@Component({
  selector: "app-team-feedback",
  imports: [FeedbackInbox],
  template: `
    <h2>Feedback</h2>
    @if (problem(); as text) {
      <p class="problem">{{ text }}</p>
    }
    <app-feedback-inbox
      [items]="items()"
      [canResolve]="true"
      [showPackage]="true"
      [paged]="true"
      [more]="next() !== null"
      [loading]="loading()"
      [(show)]="show"
      (changed)="changed()"
      (loadMore)="loadMore()"
    />
  `,
  styles: `
    h2,
    p {
      margin: 0;
    }
  `,
  host: { class: "card stack" }
})
export class TeamFeedback {
  public readonly ns = input.required<string>();

  private readonly api = inject(Api);
  private readonly session = inject(Session);
  private readonly snackBar = inject(MatSnackBar);

  protected readonly show = signal<FeedbackStatus>("open");
  /** The first page of the shown status. */
  private readonly first = resource({ params: () => ({ ns: this.ns(), status: this.show() }), loader: ({ params }) => this.api.teamFeedback(params.ns, params.status) });
  /** Pages loaded with Load more; a new first page starts over. */
  private readonly later = linkedSignal<FeedbackPage | undefined, readonly FeedbackPage[]>({ source: () => (this.first.hasValue() ? this.first.value() : undefined), computation: () => [] });
  /** Names and Git provenance of the team's packages, which feedback items name only by ID. */
  private readonly catalog = resource({ loader: () => this.api.catalog() });
  protected readonly loading = signal(false);

  private readonly pages = computed(() => (this.first.hasValue() ? [this.first.value(), ...this.later()] : []));
  protected readonly next = computed(() => this.pages().at(-1)?.nextBefore ?? null);
  protected readonly problem = computed(() => (this.first.error() === undefined ? null : ApiError.from(this.first.error()).message));
  protected readonly items = computed<readonly InboxItem[]>(() => {
    const packages = new Map((this.catalog.hasValue() ? this.catalog.value().packages : []).map((item) => [item.id, item] as const));
    return this.pages()
      .flatMap((page) => page.items)
      .map((feedback) => {
        const item = packages.get(feedback.packageId);
        return { feedback, packageId: feedback.packageId, packageName: item?.name ?? feedback.packageId, gitManaged: item?.provenance?.managedByGit === true };
      });
  });

  protected changed(): void {
    this.first.reload();
    runTask(this.session.refreshMe());
  }

  protected loadMore(): void {
    runTask(this.nextPage());
  }

  private async nextPage(): Promise<void> {
    const before = this.next();
    if (before === null || this.loading()) {
      return;
    }

    this.loading.set(true);
    try {
      const page = await this.api.teamFeedback(this.ns(), this.show(), before);
      this.later.update((pages) => [...pages, page]);
    } catch (error) {
      this.snackBar.open(ApiError.from(error).message, "Dismiss");
    } finally {
      this.loading.set(false);
    }
  }
}

/** One team: its members and their roles, directory groups, starter kit, feedback, and CI. */
@Component({
  selector: "app-team",
  imports: [RouterLink, MatButtonModule, MatProgressBarModule, Icon, TeamMembers, TeamGroups, TeamStarterKit, TeamFeedback],
  template: `
    <div class="page stack narrow">
      <a class="back" routerLink="/teams"><app-icon name="arrowBack" />Teams</a>
      @if (team.hasValue()) {
        @let current = team.value();
        <div class="page-head">
          <div>
            <h1>{{ current.displayName }}</h1>
            <p class="meta">{{ current.namespace }} · {{ current.visibility === "private" ? "Private" : "Everyone can see what it publishes" }} · {{ yourRole() }}</p>
          </div>
          <a mat-button routerLink="/skills" [queryParams]="{ team: current.namespace }">Its skills</a>
          <a mat-button routerLink="/mcp" [queryParams]="{ team: current.namespace }">Its MCP servers</a>
          @if (canPublish()) {
            <a mat-stroked-button [routerLink]="['/teams', current.namespace, 'ci']"><app-icon name="code" />CI settings</a>
          }
        </div>

        <app-team-starter-kit [bundles]="teamBundles()" [current]="current.starterKit ?? null" [manage]="canManage()" [busy]="busy()" (changed)="setStarterKit($event)" />
        <app-team-members [team]="current" [busy]="busy()" [you]="you()" (add)="add($event)" (setRole)="setRole($event)" (remove)="remove($event)" (leave)="leave(current)" />
        <app-team-groups [groups]="current.groups" [manage]="canManage()" [busy]="busy()" (bind)="bind($event)" (unbind)="unbind($event)" />
        @if (canPublish()) {
          <app-team-feedback [ns]="current.namespace" />
        }
        @if (canManage()) {
          <section class="card stack">
            <h2>Settings</h2>
            <div class="row">
              <a mat-stroked-button routerLink="/publish" [queryParams]="{ to: current.namespace }"><app-icon name="add" />Publish a skill here</a>
              <button mat-stroked-button type="button" [disabled]="busy()" (click)="shareSpace(current)"><app-icon name="share" />Who can see what it publishes</button>
              <button mat-stroked-button type="button" [disabled]="busy()" (click)="rename(current)"><app-icon name="edit" />Rename</button>
              <span class="spacer"></span>
              <button mat-button type="button" class="danger" [disabled]="busy()" (click)="remove(null)"><app-icon name="delete" />Delete team</button>
            </div>
            <p class="muted">{{ deleteNote() }}</p>
          </section>
        }
      } @else if (team.error(); as error) {
        <div class="card">
          <h1>{{ status(error) === 404 ? "Team not found" : "Couldn't load this team" }}</h1>
          <p class="muted">{{ status(error) === 404 ? "It doesn't exist, or you aren't on it. Ask one of its owners to add you." : message(error) }}</p>
        </div>
      } @else {
        <mat-progress-bar mode="indeterminate" aria-label="Loading the team" />
      }
    </div>
  `,
  styles: `
    p {
      margin: 0;
    }
  `
})
export class TeamPage {
  public readonly ns = input.required<string>();

  protected readonly session = inject(Session);
  private readonly api = inject(Api);
  private readonly dialog = inject(MatDialog);
  private readonly snackBar = inject(MatSnackBar);
  private readonly router = inject(Router);

  protected readonly team = resource({ params: () => ({ ns: this.ns() }), loader: ({ params }) => this.api.team(params.ns) });
  protected readonly catalog = resource({ loader: () => this.api.catalog() });
  protected readonly busy = signal(false);
  private readonly role = computed(() => (this.team.hasValue() ? this.team.value().role : "member"));
  protected readonly canManage = computed(() => this.role() === "owner" || this.role() === "admin");
  protected readonly canPublish = computed(() => this.role() !== "member");
  protected readonly yourRole = computed(() => {
    const role = this.role();
    return role === "admin" ? "You're an admin" : `You're ${role === "owner" ? "an" : "a"} ${roleLabels[role].toLowerCase()}`;
  });
  protected readonly teamBundles = computed(() => (this.catalog.hasValue() ? this.catalog.value().bundles.filter((bundle) => bundle.namespace === this.ns()) : []));
  protected readonly you = computed(() => this.session.me()?.account ?? "");
  protected readonly deleteNote = computed(() =>
    this.session.isAdmin()
      ? "As an admin you can delete it with everything it publishes: that is removed from every PC first."
      : "A team can be deleted once it publishes nothing and has no bundles left."
  );

  protected status(error: unknown): number {
    return ApiError.from(error).status;
  }

  protected message(error: unknown): string {
    return ApiError.from(error).message;
  }

  protected add(picked: Picked): void {
    if (picked.kind === "user") {
      runTask(this.act(() => this.api.setMemberRole(this.ns(), picked.account, "member"), `${picked.displayName} is on the team.`));
    }
  }

  protected setRole(change: RoleChange): void {
    runTask(this.act(() => this.api.setMemberRole(this.ns(), change.member.account, change.role), `${change.member.displayName} is a ${roleLabels[change.role].toLowerCase()} now.`));
  }

  protected bind(binding: Pick<GroupBinding, "group" | "role">): void {
    runTask(this.act(() => this.api.bindGroup(this.ns(), binding.group, binding.role), `Everyone in ${binding.group} is a ${roleLabels[binding.role].toLowerCase()} now.`));
  }

  protected unbind(group: string): void {
    runTask(this.act(() => this.api.unbindGroup(this.ns(), group), `${group} no longer gives a role here.`));
  }

  protected setStarterKit(bundle: string | null): void {
    runTask(this.act(() => this.api.setStarterKit(this.ns(), bundle), bundle === null ? "No starter kit." : "Members see the starter kit first now."));
  }

  /** Removes a member, or with null deletes the whole team. */
  protected remove(member: Member | null): void {
    runTask(member === null ? this.confirmDelete() : this.confirmRemove(member));
  }

  protected leave(team: Team): void {
    runTask(this.confirmLeave(team));
  }

  protected shareSpace(team: Team): void {
    runTask(this.openShare(team));
  }

  protected rename(team: Team): void {
    runTask(this.askName(team));
  }

  private async confirmRemove(member: Member): Promise<void> {
    const confirmed = await prompt(this.dialog, {
      title: `Remove ${member.displayName}?`,
      message: "They can no longer publish here. If the team keeps things private, they stop seeing them too, unless a directory group still includes them.",
      confirm: "Remove",
      danger: true
    });
    if (confirmed !== undefined) {
      await this.act(() => this.api.removeMember(this.ns(), member.account), `${member.displayName} was removed.`);
    }
  }

  private async confirmLeave(team: Team): Promise<void> {
    const confirmed = await prompt(this.dialog, {
      title: `Leave ${team.displayName}?`,
      message: "You can no longer publish here. To come back, ask one of its owners to add you again.",
      confirm: "Leave",
      danger: true
    });
    const account = this.session.me()?.account;
    if (confirmed === undefined || account === undefined) {
      return;
    }

    if (await this.act(() => this.api.removeMember(team.namespace, account), `You left ${team.displayName}.`, false)) {
      await this.session.refreshMe();
      await this.router.navigate(["/teams"]);
    }
  }

  private async confirmDelete(): Promise<void> {
    const confirmed = await prompt(this.dialog, {
      title: "Delete this team?",
      message: this.session.isAdmin()
        ? "Everything it publishes is removed from every PC, and its members and settings are deleted. This can't be undone."
        : "Its members and settings are removed. This can't be undone.",
      confirm: "Delete",
      danger: true
    });
    if (confirmed !== undefined && (await this.act(() => this.api.deleteTeam(this.ns()), "Team deleted.", false))) {
      await this.session.refreshMe();
      await this.router.navigate(["/teams"]);
    }
  }

  private async openShare(team: Team): Promise<void> {
    if (await share(this.dialog, { namespace: team.namespace, label: `everything in ${team.displayName}`, spaceName: team.displayName, owners: `members of ${team.displayName}` })) {
      this.snackBar.open("Saved. A package's own setting still wins over the team's.", undefined, { duration: 5000 });
      this.team.reload();
    }
  }

  private async askName(team: Team): Promise<void> {
    const name = await prompt(this.dialog, {
      title: "Rename the team",
      message: "The new name shows everywhere the team's packages do. Its namespace stays the same.",
      confirm: "Rename",
      field: { label: "Team name", hint: "Up to 120 characters", required: true, single: true, value: team.displayName }
    });
    if (name !== undefined) {
      await this.act(() => this.api.renameTeam(team.namespace, name), "Renamed.");
    }
  }

  /** Runs a change, reports it, and reloads the team; false when it failed. */
  private async act(change: () => Promise<unknown>, done?: string, reload = true): Promise<boolean> {
    this.busy.set(true);
    try {
      await change();
      if (done !== undefined) {
        this.snackBar.open(done, undefined, { duration: 4000 });
      }

      if (reload) {
        this.team.reload();
      }

      return true;
    } catch (error) {
      this.snackBar.open(ApiError.from(error).message, "Dismiss");
      return false;
    } finally {
      this.busy.set(false);
    }
  }
}
