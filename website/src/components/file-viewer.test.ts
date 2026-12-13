/* Browser interaction tests for FileViewer (SKILL.md frontmatter, Copy Markdown, Rendered/Raw toggle,
 * relative archive link navigation to SQL CodeView) and Mermaid rendering on HelpPage. */

import { fakeSignIn } from "@basis/ui";
import {
  cleanup,
  expectAccessible,
  fixtureBody,
  mockApi,
  renderApp,
  screen,
  userEvent,
  waitFor,
} from "@basis/ui/testing";
import { http, HttpResponse } from "msw";
import { afterAll, afterEach, describe, expect, test } from "vite-plus/test";

import { routeTree } from "#routes.ts";

const meBlob = await fixtureBody("me.json");
const catalogBlob = await fixtureBody("catalog.json");
const reviewsBlob = await fixtureBody("admin-reviews.json");
const pkgBlob = await fixtureBody("package-official-sql-review.json");
const filesBlob = await fixtureBody("package-files-official-sql-review.json");
const skillBlob = await fixtureBody("package-file-skill-md.json");
const sqlBlob = await fixtureBody("package-file-query-sql.json");

const api = await mockApi(
  // The shell loads the catalog on every page, for Ctrl+K's package search.
  http.get(
    "/api/v2/catalog",
    async () =>
      new HttpResponse(await catalogBlob.text(), {
        headers: { "Content-Type": "application/json" },
      }),
  ),
  http.get(
    "/api/v2/me",
    async () =>
      new HttpResponse(await meBlob.text(), { headers: { "Content-Type": "application/json" } }),
  ),
  http.get(
    "/api/v2/admin/reviews",
    async () =>
      new HttpResponse(await reviewsBlob.text(), {
        headers: { "Content-Type": "application/json" },
      }),
  ),
  http.get(
    "/api/v2/packages/official/sql-review",
    async () =>
      new HttpResponse(await pkgBlob.text(), { headers: { "Content-Type": "application/json" } }),
  ),
  http.get(
    "/api/v2/packages/official/sql-review/versions/1.2.0/files",
    async () =>
      new HttpResponse(await filesBlob.text(), { headers: { "Content-Type": "application/json" } }),
  ),
  http.get("/api/v2/packages/official/sql-review/versions/1.2.0/file", async ({ request }) => {
    const filePath = new URL(request.url).searchParams.get("path");
    const chosen = filePath === "skills/sql-review/examples/query.sql" ? sqlBlob : skillBlob;
    return new HttpResponse(await chosen.arrayBuffer(), {
      headers: { "Content-Type": "application/octet-stream" },
    });
  }),
);

afterEach(() => {
  cleanup();
  api.reset();
});

afterAll(async () => {
  await api.close();
});

describe("Portal Markdown & FileViewer", () => {
  test("renders SKILL.md with frontmatter, toggles Rendered/Raw, and opens relative archive links", async () => {
    const user = userEvent.setup();
    const { container } = renderApp(routeTree, "/p/official/sql-review", { signIn: fakeSignIn() });

    await waitFor(
      () => {
        expect(screen.getByRole("heading", { level: 2, name: /Checklist/u })).toBeTruthy();
      },
      { timeout: 5000 },
    );

    expect(screen.getByText("name")).toBeTruthy();
    expect(screen.getByRole("button", { name: "Copy Markdown" })).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Raw" }));
    expect(
      screen.getByRole("figure", { name: "Raw source of skills/sql-review/SKILL.md" }),
    ).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Rendered" }));
    const relLink = await screen.findByRole("button", { name: "sample query" });
    await user.click(relLink);

    await waitFor(() => {
      expect(
        screen.getByRole("figure", { name: "Contents of skills/sql-review/examples/query.sql" }),
      ).toBeTruthy();
    });
    expect(screen.getByRole("button", { name: "Copy file" })).toBeTruthy();
    await expectAccessible(container);
  });

  test("renders Mermaid flowchart lazily on /help/getting-started with Copy guide button", async () => {
    const { container } = renderApp(routeTree, "/help/getting-started", { signIn: fakeSignIn() });

    await waitFor(() => {
      expect(
        screen.getByRole("heading", { level: 2, name: /1\. Install the desktop app/u }),
      ).toBeTruthy();
    });

    expect(screen.getByRole("button", { name: "Copy Markdown guide" })).toBeTruthy();

    const mermaidHost = document.querySelector('[data-slot="mermaid-block"]');
    expect(mermaidHost).toBeTruthy();
    mermaidHost?.scrollIntoView();

    await waitFor(
      () => {
        const diagram = document.querySelector('[data-slot="mermaid-block"] svg[role="img"]');
        expect(diagram).toBeTruthy();
      },
      { timeout: 10_000 },
    );
    await expectAccessible(container);
  });
});
