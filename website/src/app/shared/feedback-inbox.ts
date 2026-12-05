import { Component, computed, inject, input, model, output, signal } from "@angular/core";
import { MatButtonModule } from "@angular/material/button";
import { MatButtonToggleModule } from "@angular/material/button-toggle";
import { MatSnackBar } from "@angular/material/snack-bar";
import { RouterLink } from "@angular/router";
import type { Feedback, FeedbackStatus } from "../api";
import { Api, ApiError } from "../api";
import { contextFacts, feedbackKindLabels, feedbackMarkdown, sortFeedback } from "../feedback";
import { formatAge } from "../format";
import { Icon } from "./icon";
import { copyText, runTask } from "./tasks";

/** A feedback item with the package it is about, which a team's inbox mixes. */
export interface InboxItem {
  readonly feedback: Feedback;
  /** `ns/pkg`. */
  readonly packageId: string;
  readonly packageName: string;
  /** Published from Git, so the publisher copies it into an issue there. */
  readonly gitManaged: boolean;
}

@Component({
  selector: "app-feedback-row",
  imports: [RouterLink, MatButtonModule, Icon],
  template: `
    <div class="row">
      <span [class]="item().feedback.kind === 'bug' ? 'badge rejected' : 'badge'">{{ kind() }}</span>
      <span [class]="item().feedback.status === 'open' ? 'badge pending' : 'badge live'">{{ item().feedback.status === "open" ? "Open" : "Resolved" }}</span>
      @if (showPackage()) {
        <a [routerLink]="['/p', ns(), pkg()]">{{ item().packageName }}</a>
      }
      <span class="spacer"></span>
      <span class="muted">{{ from() }}</span>
    </div>
    <p class="text">{{ item().feedback.text }}</p>
    @if (facts().length > 0) {
      <p class="muted small">{{ facts() }}</p>
    }
    <div class="row">
      @if (canResolve()) {
        <button mat-button type="button" [disabled]="busy()" (click)="toggle()">{{ item().feedback.status === "open" ? "Mark resolved" : "Reopen" }}</button>
      }
      @if (item().gitManaged) {
        <button mat-button type="button" (click)="copy()"><app-icon name="code" />Copy as Markdown</button>
      }
    </div>
  `,
  styles: `
    :host {
      display: grid;
      gap: 0.35rem;
      padding: 0.75rem 0;
      border-bottom: var(--border);
    }
    p {
      margin: 0;
    }
    .text {
      white-space: pre-line;
      overflow-wrap: anywhere;
    }
    .small {
      font: var(--mat-sys-body-small);
    }
  `
})
export class FeedbackRow {
  public readonly item = input.required<InboxItem>();
  public readonly canResolve = input.required<boolean>();
  public readonly showPackage = input.required<boolean>();
  public readonly changed = output();

  private readonly api = inject(Api);
  private readonly snackBar = inject(MatSnackBar);
  protected readonly busy = signal(false);

  protected readonly ns = computed(() => this.item().packageId.split("/")[0] ?? "");
  protected readonly pkg = computed(() => this.item().packageId.split("/")[1] ?? "");
  protected readonly kind = computed(() => feedbackKindLabels[this.item().feedback.kind]);
  protected readonly from = computed(() => {
    const feedback = this.item().feedback;
    const who = feedback.submittedByName === "" ? feedback.submittedBy : feedback.submittedByName;
    return `${who === "" ? "" : `${who}, `}${formatAge(feedback.createdAt)}`;
  });
  protected readonly facts = computed(() =>
    contextFacts(this.item().feedback.context)
      .map((fact) => `${fact.label}: ${fact.value}`)
      .join(" · ")
  );

  protected toggle(): void {
    runTask(this.setStatus(this.item().feedback.status === "open" ? "resolved" : "open"));
  }

  protected copy(): void {
    const item = this.item();
    runTask(copyText(this.snackBar, feedbackMarkdown(item.feedback, item.packageId, `${location.origin}/p/${item.packageId}`)));
  }

  private async setStatus(status: FeedbackStatus): Promise<void> {
    this.busy.set(true);
    try {
      await this.api.setFeedbackStatus(this.item().feedback.id, status);
      this.changed.emit();
    } catch (error) {
      this.snackBar.open(ApiError.from(error).message, "Dismiss");
    } finally {
      this.busy.set(false);
    }
  }
}

/** Feedback on one package or a team's packages: open first, with the resolved ones a click away. */
@Component({
  selector: "app-feedback-inbox",
  imports: [MatButtonModule, MatButtonToggleModule, FeedbackRow],
  template: `
    <mat-button-toggle-group aria-label="Which feedback" hideSingleSelectionIndicator [value]="show()" (change)="setShow($event.value)">
      <mat-button-toggle value="open">{{ openLabel() }}</mat-button-toggle>
      <mat-button-toggle value="resolved">{{ resolvedLabel() }}</mat-button-toggle>
    </mat-button-toggle-group>
    @for (item of shown(); track item.feedback.id) {
      <app-feedback-row [item]="item" [canResolve]="canResolve()" [showPackage]="showPackage()" (changed)="changed.emit()" />
    } @empty {
      <p class="muted">{{ show() === "open" ? "Nothing open." : "Nothing resolved yet." }}</p>
    }
    @if (more()) {
      <button mat-button type="button" class="more" [disabled]="loading()" (click)="loadMore.emit()">Load more</button>
    }
  `,
  styles: `
    :host {
      display: grid;
      gap: 0.5rem;
    }
    mat-button-toggle-group,
    .more {
      justify-self: start;
    }
  `
})
export class FeedbackInbox {
  public readonly items = input.required<readonly InboxItem[]>();
  /** Publishers and owners resolve; anyone else sees their own feedback only. */
  public readonly canResolve = input.required<boolean>();
  /** A team's inbox names the package of each item. */
  public readonly showPackage = input(false);
  /**
   * The items are one page of the shown status at a time, so the inbox can't count them: the toggle carries no
   * counts, and Load more asks for the next page.
   */
  public readonly paged = input(false);
  /** Another page waits. */
  public readonly more = input(false);
  public readonly loading = input(false);
  public readonly changed = output();
  public readonly loadMore = output();

  public readonly show = model<FeedbackStatus>("open");
  private readonly sorted = computed(() => {
    const order = sortFeedback(this.items().map((item) => item.feedback));
    return [...this.items()].sort((a, b) => order.indexOf(a.feedback) - order.indexOf(b.feedback));
  });
  protected readonly open = computed(() => this.sorted().filter((item) => item.feedback.status === "open"));
  protected readonly resolved = computed(() => this.sorted().filter((item) => item.feedback.status === "resolved"));
  protected readonly shown = computed(() => (this.show() === "open" ? this.open() : this.resolved()));
  protected readonly openLabel = computed(() => (this.paged() ? "Open" : `Open (${String(this.open().length)})`));
  protected readonly resolvedLabel = computed(() => (this.paged() ? "Resolved" : `Resolved (${String(this.resolved().length)})`));

  protected setShow(value: unknown): void {
    if (value === "open" || value === "resolved") {
      this.show.set(value);
    }
  }
}
