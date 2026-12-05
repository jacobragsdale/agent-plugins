import { Component, computed, input, output, signal } from "@angular/core";
import { MatButtonModule } from "@angular/material/button";
import { MatFormFieldModule } from "@angular/material/form-field";
import { MatInputModule } from "@angular/material/input";
import { MatSelectModule } from "@angular/material/select";
import type { CatalogBundle, GroupBinding, Member, Team, TeamRole } from "../api";
import { Icon } from "../shared/icon";
import type { Picked } from "../shared/people-picker";
import { PeoplePicker } from "../shared/people-picker";

export const roleLabels: Readonly<Record<TeamRole, string>> = { owner: "Owner", publisher: "Publisher", member: "Member" };
const roles: readonly TeamRole[] = ["owner", "publisher", "member"];

function isRole(value: unknown): value is TeamRole {
  return roles.some((role) => role === value);
}

export interface RoleChange {
  readonly member: Member;
  readonly role: TeamRole;
}

/** One member: their role, which owners change, and Leave on your own row. */
@Component({
  selector: "app-team-member-row",
  imports: [MatButtonModule, MatFormFieldModule, MatSelectModule, Icon],
  template: `
    <app-icon name="person" />
    <span class="grow">
      {{ member().displayName }} <span class="muted">{{ member().account }}</span>
    </span>
    @if (manage() && !you()) {
      <mat-form-field appearance="outline" subscriptSizing="dynamic" class="role">
        <mat-select [value]="member().role" [disabled]="busy()" [attr.aria-label]="'Role of ' + member().displayName" (selectionChange)="choose($event.value)">
          @for (option of roles; track option) {
            <mat-option [value]="option">{{ roleLabels[option] }}</mat-option>
          }
        </mat-select>
      </mat-form-field>
      <button mat-button type="button" class="danger" [disabled]="busy()" (click)="remove.emit()">Remove</button>
    } @else {
      <span class="badge team">{{ roleLabels[member().role] }}</span>
      <button mat-button type="button" [hidden]="!you() || !canLeave()" [disabled]="busy()" (click)="leave.emit()">Leave team</button>
    }
  `,
  styles: `
    :host {
      display: flex;
      flex-wrap: wrap;
      align-items: center;
      gap: 0.5rem;
      padding: 0.5rem 0;
      border-bottom: var(--border);
    }
    .grow {
      flex: 1 1 16rem;
    }
    .role {
      width: 10rem;
    }
  `
})
export class TeamMemberRow {
  public readonly member = input.required<Member>();
  public readonly manage = input.required<boolean>();
  public readonly you = input.required<boolean>();
  /** The last owner stays until they make someone else an owner. */
  public readonly canLeave = input.required<boolean>();
  public readonly busy = input.required<boolean>();
  public readonly role = output<TeamRole>();
  public readonly remove = output();
  public readonly leave = output();

  protected readonly roles = roles;
  protected readonly roleLabels = roleLabels;

  protected choose(value: unknown): void {
    if (isRole(value) && value !== this.member().role) {
      this.role.emit(value);
    }
  }
}

/** Who is on the team and their roles; owners add people and change roles. */
@Component({
  selector: "app-team-members",
  imports: [PeoplePicker, TeamMemberRow],
  template: `
    <h2>Members ({{ team().members.length }})</h2>
    <p class="muted">Owners run the team, its CI tokens, and its starter kit. Publishers publish and answer feedback. Members install what the team keeps private.</p>
    @if (manage()) {
      <app-people-picker label="Add people" (picked)="add.emit($event)" />
    }
    @for (member of team().members; track member.account) {
      <app-team-member-row
        [member]="member"
        [manage]="manage()"
        [you]="isYou(member)"
        [canLeave]="!(member.role === 'owner' && lastOwner())"
        [busy]="busy()"
        (role)="setRole.emit({ member, role: $event })"
        (remove)="remove.emit(member)"
        (leave)="leave.emit()"
      />
    }
  `,
  styles: `
    p {
      margin: 0;
    }
  `,
  host: { class: "card stack" }
})
export class TeamMembers {
  public readonly team = input.required<Team>();
  public readonly busy = input.required<boolean>();
  /** The signed-in account, whose row offers Leave instead. */
  public readonly you = input.required<string>();
  public readonly add = output<Picked>();
  public readonly setRole = output<RoleChange>();
  public readonly remove = output<Member>();
  public readonly leave = output();

  protected readonly manage = computed(() => this.team().role === "owner" || this.team().role === "admin");
  protected readonly lastOwner = computed(() => this.team().members.filter((member) => member.role === "owner").length === 1);

  protected isYou(member: Member): boolean {
    return member.account.toLowerCase() === this.you().toLowerCase();
  }
}

/** AD or Entra groups whose members all get a role, so the team follows the directory. */
@Component({
  selector: "app-team-groups",
  imports: [MatButtonModule, MatFormFieldModule, MatInputModule, MatSelectModule, Icon],
  template: `
    <h2>Directory groups</h2>
    <p class="muted">Everyone in a group gets its role here, and loses it when they leave the group.</p>
    @for (binding of groups(); track binding.group) {
      <div class="row binding">
        <app-icon name="group" />
        <code class="grow">{{ binding.group }}</code>
        <span class="badge team">{{ roleLabels[binding.role] }}</span>
        <button mat-button type="button" class="danger" [hidden]="!manage()" [disabled]="busy()" (click)="unbind.emit(binding.group)">Remove</button>
      </div>
    } @empty {
      <p class="muted">No groups yet.</p>
    }
    @if (manage()) {
      <form class="row" (submit)="submit($event)">
        <mat-form-field appearance="outline" subscriptSizing="dynamic" class="grow">
          <mat-label>Group</mat-label>
          <input matInput placeholder="CONTOSO\\data-engineers" [value]="group()" (input)="setGroup($event)" />
        </mat-form-field>
        <mat-form-field appearance="outline" subscriptSizing="dynamic">
          <mat-label>Role</mat-label>
          <mat-select [value]="role()" (selectionChange)="setRole($event.value)">
            @for (option of roles; track option) {
              <mat-option [value]="option">{{ roleLabels[option] }}</mat-option>
            }
          </mat-select>
        </mat-form-field>
        <button mat-stroked-button type="submit" [disabled]="busy() || group().trim() === ''"><app-icon name="add" />Add group</button>
      </form>
    }
  `,
  styles: `
    p {
      margin: 0;
    }
    .grow {
      flex: 1 1 14rem;
    }
    .binding {
      border-bottom: var(--border);
      padding: 0.25rem 0;
    }
  `,
  host: { class: "card stack" }
})
export class TeamGroups {
  public readonly groups = input.required<readonly GroupBinding[]>();
  public readonly manage = input.required<boolean>();
  public readonly busy = input.required<boolean>();
  public readonly bind = output<Pick<GroupBinding, "group" | "role">>();
  public readonly unbind = output<string>();

  protected readonly roles = roles;
  protected readonly roleLabels = roleLabels;
  protected readonly group = signal("");
  protected readonly role = signal<TeamRole>("member");

  protected setGroup(event: Event): void {
    this.group.set(event.target instanceof HTMLInputElement ? event.target.value : "");
  }

  protected setRole(value: unknown): void {
    if (isRole(value)) {
      this.role.set(value);
    }
  }

  protected submit(event: SubmitEvent): void {
    event.preventDefault();
    const group = this.group().trim();
    if (group !== "") {
      this.bind.emit({ group, role: this.role() });
      this.group.set("");
    }
  }
}

/** The bundle the team's members see first on the home page; owners pick one of the team's bundles. */
@Component({
  selector: "app-team-starter-kit",
  imports: [MatFormFieldModule, MatSelectModule],
  template: `
    <h2>Starter kit</h2>
    <p class="muted">Members see it at the top of the home page, with Install all.</p>
    @if (manage()) {
      <mat-form-field appearance="outline" subscriptSizing="dynamic">
        <mat-label>Recommended bundle</mat-label>
        <mat-select [value]="current() ?? ''" [disabled]="busy()" (selectionChange)="choose($event.value)">
          <mat-option value="">None</mat-option>
          @for (bundle of bundles(); track bundle.id) {
            <mat-option [value]="bundle.id">{{ bundle.name }}</mat-option>
          }
        </mat-select>
        <mat-hint>{{ bundles().length === 0 ? "Make a bundle in this team first." : "" }}</mat-hint>
      </mat-form-field>
    } @else {
      <p>{{ currentName() }}</p>
    }
  `,
  styles: `
    p {
      margin: 0;
    }
    mat-form-field {
      max-width: 24rem;
    }
  `,
  host: { class: "card stack" }
})
export class TeamStarterKit {
  /** The team's own bundles. */
  public readonly bundles = input.required<readonly CatalogBundle[]>();
  public readonly current = input.required<string | null>();
  public readonly manage = input.required<boolean>();
  public readonly busy = input.required<boolean>();
  public readonly changed = output<string | null>();

  protected readonly currentName = computed(() => {
    const current = this.current();
    return current === null ? "None yet." : (this.bundles().find((bundle) => bundle.id === current)?.name ?? current);
  });

  protected choose(value: unknown): void {
    if (typeof value === "string") {
      this.changed.emit(value === "" ? null : value);
    }
  }
}
