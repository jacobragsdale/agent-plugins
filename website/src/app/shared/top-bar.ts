import { NgOptimizedImage } from "@angular/common";
import { Component, computed, inject } from "@angular/core";
import { MatButtonModule } from "@angular/material/button";
import { MatMenuModule } from "@angular/material/menu";
import { MatProgressBarModule } from "@angular/material/progress-bar";
import { RouterLink, RouterLinkActive } from "@angular/router";
import { Session } from "../session";
import { Icon } from "./icon";

/** The signed-in person, the Publish menu, and (development only) sign-out. */
@Component({
  selector: "app-account",
  imports: [RouterLink, MatButtonModule, MatMenuModule, Icon],
  template: `
    @if (session.me(); as me) {
      <a mat-icon-button routerLink="/notifications" class="bell" [attr.aria-label]="bellLabel()">
        <app-icon name="notifications" />
        @if (me.unreadNotifications > 0) {
          <span class="dot" aria-hidden="true">{{ me.unreadNotifications > 99 ? "99+" : me.unreadNotifications }}</span>
        }
      </a>
      <button mat-flat-button type="button" [matMenuTriggerFor]="publish"><app-icon name="add" />Publish</button>
      <mat-menu #publish="matMenu" xPosition="before">
        <a mat-menu-item routerLink="/publish"><app-icon name="description" />Skill</a>
        <a mat-menu-item routerLink="/publish/mcp"><app-icon name="code" />MCP Server</a>
        <a mat-menu-item routerLink="/bundles/new"><app-icon name="layers" />Bundle</a>
      </mat-menu>
      <span class="who" [title]="me.account">{{ me.displayName }}</span>
      @if (session.devSignedIn()) {
        <button mat-button type="button" (click)="signOut()">Sign out</button>
      }
    }
  `,
  styles: `
    :host {
      display: flex;
      align-items: center;
      gap: 0.75rem;
    }
    .who {
      color: var(--muted);
      font: var(--mat-sys-label-large);
    }
    .bell {
      position: relative;
    }
    .dot {
      position: absolute;
      top: 2px;
      right: 0;
      min-width: 1.1rem;
      border-radius: 999px;
      padding: 0 0.25rem;
      background: var(--mat-sys-error);
      color: var(--mat-sys-on-error);
      font: var(--mat-sys-label-small);
      line-height: 1.1rem;
    }
    @media (max-width: 720px) {
      .who {
        display: none;
      }
    }
  `
})
export class Account {
  protected readonly session = inject(Session);
  protected readonly bellLabel = computed(() => {
    const unread = this.session.me()?.unreadNotifications ?? 0;
    return unread === 0 ? "Notifications" : `Notifications, ${String(unread)} unread`;
  });

  protected signOut(): void {
    this.session.signOut();
  }
}

@Component({
  selector: "app-top-bar",
  imports: [NgOptimizedImage, RouterLink, RouterLinkActive, MatProgressBarModule, Account],
  template: `
    <div class="bar">
      <a class="brand" routerLink="/">
        <img ngSrc="icon.svg" alt="" width="26" height="26" priority />
        <span class="name">Agent Plugins</span>
      </a>
      <nav aria-label="Main">
        <a routerLink="/skills" routerLinkActive="active" ariaCurrentWhenActive="page">Skills</a>
        <a routerLink="/mcp" routerLinkActive="active" ariaCurrentWhenActive="page">MCP Servers</a>
        <a routerLink="/bundles" routerLinkActive="active" ariaCurrentWhenActive="page">Bundles</a>
        @if (session.me()) {
          <a routerLink="/teams" routerLinkActive="active" ariaCurrentWhenActive="page">Teams</a>
          <a routerLink="/library" routerLinkActive="active" ariaCurrentWhenActive="page">
            My Library
            @if (waiting() > 0) {
              <span class="count">{{ waiting() }}<span class="visually-hidden"> problem reports and feedback waiting for you</span></span>
            }
          </a>
        }
        @if (session.isAdmin()) {
          <a routerLink="/admin" routerLinkActive="active" ariaCurrentWhenActive="page">
            Admin
            @if (session.pendingReviews() > 0) {
              <span class="count">{{ session.pendingReviews() }}<span class="visually-hidden"> reviews and reports waiting for an admin</span></span>
            }
          </a>
        }
      </nav>
      <span class="spacer"></span>
      <app-account />
    </div>
    @if (session.state().kind === "loading") {
      <mat-progress-bar mode="indeterminate" aria-label="Signing in" />
    }
  `,
  styleUrl: "./top-bar.scss"
})
export class TopBar {
  protected readonly session = inject(Session);

  /** Open problem reports and feedback on what the caller publishes; My Library lists them. */
  protected readonly waiting = computed(() => {
    const me = this.session.me();
    return me === null ? 0 : me.reportsWaiting + me.openFeedback;
  });
}
