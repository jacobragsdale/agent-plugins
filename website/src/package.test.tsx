import { act, cleanup, render, screen, userEvent } from "@basis/ui/testing";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vite-plus/test";
import type { AnchorHTMLAttributes } from "react";

import { keys } from "#api/client.ts";
import type { Me, PackageDetail, RepoBinding } from "#api/client.ts";
import { DeviceReviewProvider } from "#components/device-review.tsx";
import { PackagePage } from "#pages/package.tsx";

vi.mock("@tanstack/react-router", () => ({
  Link: ({ children, ...rest }: AnchorHTMLAttributes<HTMLAnchorElement> & { to?: string }) => (
    <a href={rest.to ?? "/"} {...rest}>
      {children}
    </a>
  ),
  useLocation: () => "",
  useNavigate: () => vi.fn(),
}));
// Monaco brings stylesheets that node mode cannot load.
vi.mock("@basis/ui/editor", () => ({ CodeEditor: () => null, MarkdownPreview: () => null }));

const me: Me = {
  account: "CONTOSO\\alice",
  namespace: "alice",
  displayName: "Alice",
  namespaces: ["alice", "data-team"],
  admin: false,
  groups: [],
  teams: [],
  devices: [],
};

const plugins: RepoBinding = {
  id: 7,
  namespace: "data-team",
  repoUrl: "https://git.example.com/data/plugins",
  protectedRef: "main",
  sourceRoot: "plugins",
  defaultVisibility: "private",
  createdBy: "CONTOSO\\alice",
  createdAt: "2026-12-01T00:00:00Z",
};
const reports = { ...plugins, id: 9, sourceRoot: "reports", protectedRef: "release" };

function renderPackage(
  bindings: readonly RepoBinding[],
  changes: Partial<PackageDetail> = {},
  ns = "data-team",
) {
  const detail = {
    id: `${ns}/sql-lint`,
    namespace: ns,
    packageId: "sql-lint",
    kind: "skill",
    name: "SQL Lint",
    description: "Checks SQL.",
    version: "1.0.0",
    tags: [],
    components: [{ kind: "skill", name: "sql-lint" }],
    mcpServers: [],
    versions: [],
    activeUsers: 0,
    owned: true,
    canManage: true,
    managedByGit: false,
    ...changes,
  };
  const queryClient = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: Infinity } },
  });
  queryClient.setQueryData(keys.me, me);
  queryClient.setQueryData(keys.downloads, { release: null });
  queryClient.setQueryData(keys.pkg(ns, "sql-lint"), detail);
  queryClient.setQueryData(keys.bindings(ns), bindings);
  const posts: { url: string; body: unknown }[] = [];
  vi.stubGlobal("fetch", async (input: RequestInfo | URL, init?: RequestInit) => {
    const url = input instanceof Request ? input.url : String(input);
    if (init?.method === "POST") {
      posts.push({ url, body: JSON.parse(typeof init.body === "string" ? init.body : "{}") });
      return Response.json({});
    }
    return new Promise<Response>(() => {});
  });
  render(
    <QueryClientProvider client={queryClient}>
      <DeviceReviewProvider path="/">
        <PackagePage ns={ns} pkg="sql-lint" />
      </DeviceReviewProvider>
    </QueryClientProvider>,
  );
  return posts;
}

const move = () => screen.queryByText("Move to Git", { selector: "button" });

describe("moving a package to Git", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("names the repository, branch and folder before moving to the only binding", async () => {
    const confirm = vi.fn(() => false);
    vi.stubGlobal("confirm", confirm);
    const posts = renderPackage([plugins]);
    expect(screen.queryByLabelText("Repository")).toBeNull();

    await act(async () => move()?.click());
    const question = String(confirm.mock.calls.at(0)?.at(0));
    expect(question).toContain("Repository: https://git.example.com/data/plugins");
    expect(question).toContain("Branch: main");
    expect(question).toContain("Folder: plugins");
    expect(question).toContain("Direct publishing stops.");
    expect(posts).toEqual([]);

    confirm.mockReturnValue(true);
    await act(async () => move()?.click());
    expect(posts).toHaveLength(1);
    expect(posts[0]?.url).toContain("/v2/packages/data-team/sql-lint/adopt-git");
    expect(posts[0]?.body).toEqual({ bindingId: 7 });
  });

  it("waits for a choice between several bindings", async () => {
    vi.stubGlobal("confirm", () => true);
    const posts = renderPackage([plugins, reports]);
    expect(move()?.hasAttribute("disabled")).toBe(true);
    await userEvent.selectOptions(screen.getByLabelText("Repository"), "9");
    await act(async () => move()?.click());
    expect(posts[0]?.body).toEqual({ bindingId: 9 });
  });

  it.each([
    ["no repository is registered", [], {}, "data-team"],
    [
      "the only binding is revoked",
      [{ ...plugins, revokedAt: plugins.createdAt }],
      {},
      "data-team",
    ],
    ["Git already manages it", [plugins], { managedByGit: true }, "data-team"],
    ["the viewer may not manage it", [plugins], { canManage: false }, "data-team"],
    ["it is a personal package", [plugins], {}, "alice"],
  ] as const)("is not offered when %s", (_reason, bindings, changes, ns) => {
    renderPackage(bindings, changes, ns);
    expect(screen.getByText("Package ID")).toBeTruthy();
    expect(move()).toBeNull();
  });
});
