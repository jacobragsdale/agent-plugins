import { TestBed } from "@angular/core/testing";
import { provideRouter, Router } from "@angular/router";
import { confirmLeave, routes } from "./app.routes";
import type { SessionState } from "./session";
import { Session } from "./session";

describe("help routes", () => {
  it("redirects the bare /help and old addresses", async () => {
    TestBed.configureTestingModule({ providers: [provideRouter(routes)] });
    const router = TestBed.inject(Router);
    for (const [url, landed] of [
      ["/help", "/help/getting-started"],
      ["/help/source-manifest", "/help/manifest"],
      ["/help/ci", "/help/ci"],
      ["/browse?tag=sql", "/skills?tag=sql"],
      ["/mine", "/library"],
      ["/help/source-repository", "/help/source-repository"],
      ["/", "/"],
      ["/help/publish", "/help/publish"]
    ] as const) {
      await router.navigateByUrl(url);
      expect(router.url).toBe(landed);
    }
  });
});

describe("admin route", () => {
  it("sends everyone else to the home page", async () => {
    const signedOut: SessionState = { kind: "signed-out", devSignIn: false };
    TestBed.configureTestingModule({ providers: [provideRouter(routes), { provide: Session, useValue: { ready: () => Promise.resolve(signedOut) } }] });
    const router = TestBed.inject(Router);
    await router.navigateByUrl("/admin");
    expect(router.url).toBe("/");
  });
});

describe("publish routes", () => {
  it("ask before leaving unsaved work", () => {
    for (const path of ["publish", "p/:ns/:pkg/upload", "publish/mcp", "p/:ns/:pkg/edit-mcp"]) {
      expect(routes.find((route) => route.path === path)?.canDeactivate).toEqual([confirmLeave]);
    }
  });
});
