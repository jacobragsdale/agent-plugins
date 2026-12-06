import { describe, expect, it } from "vitest";
import type { AppIdentity, CatalogItem } from "../ipc/schemas";
import { compareCards, defaultExpanded, groupSummary, page, pagedSpaces, rankSpaces, spaceLabel, spaceTier, spaceTiers } from "./feed";
import type { Space } from "./feed";
import { fixtureState, makeItem } from "./testing";

const identity: AppIdentity = {
  account: "CONTOSO\\sam",
  namespace: "me",
  displayName: "Sam Lee",
  admin: false,
  authMode: "Windows sign-in",
  namespaces: ["me", "zeta"],
  teams: [{ namespace: "zeta", displayName: "Zeta Team", owner: false }],
  suggestionsWaiting: 0,
  reportsWaiting: 0,
  unreadNotifications: 0
};

const spaces: readonly CatalogItem[] = [
  makeItem("zeta/one", { name: "Zeta one" }),
  makeItem("official/two", { name: "Official two" }),
  makeItem("me/three", { name: "Mine" }),
  makeItem("alpha/four", { name: "Alpha four", activeUsers: 3 }),
  makeItem("beta/five", { name: "Beta five", status: "installed" })
];

function order(items: readonly CatalogItem[], who: AppIdentity | null = identity): readonly string[] {
  return rankSpaces(items, spaceTiers(items, who), who, "used").map((space) => space.namespace);
}

describe("rankSpaces", () => {
  it("puts my teams, then official, my own space, what I installed from, then the rest", () => {
    expect(order(spaces)).toEqual(["zeta", "official", "me", "beta", "alpha"]);
  });

  it("moves a space with something shared with me up to second", () => {
    expect(order([...spaces, makeItem("alpha/shared", { name: "Shared", sharedWithYou: true })])).toEqual(["zeta", "alpha", "official", "me", "beta"]);
  });

  it("orders the long tail by its most-used package, then by name", () => {
    const tail = [makeItem("gamma/a", { name: "A", activeUsers: 3 }), makeItem("delta/b", { name: "B", activeUsers: 40 }), makeItem("eps/c", { name: "C", activeUsers: 40 })];
    expect(order(tail)).toEqual(["delta", "eps", "gamma"]);
  });

  it("keeps a team space first even when it also holds a share", () => {
    expect(spaceTier("zeta", [makeItem("zeta/x", { name: "X", sharedWithYou: true })], identity)).toBe(0);
  });

  it("works signed out: official first, then what is installed, then the rest by use", () => {
    expect(order(spaces, null)).toEqual(["official", "beta", "alpha", "me", "zeta"]);
  });
});

describe("defaultExpanded", () => {
  const space = (namespace: string, tier: Space["tier"]): Space => ({ namespace, label: namespace, tier, items: [] });

  it("opens every team space", () => {
    expect([...defaultExpanded([space("zeta", 0), space("ops", 0), space("official", 2)])]).toEqual(["zeta", "ops"]);
  });

  it("opens only the first space when there is no team space", () => {
    expect([...defaultExpanded([space("official", 2), space("beta", 4)])]).toEqual(["official"]);
    expect([...defaultExpanded([])]).toEqual([]);
  });
});

describe("cards and paging", () => {
  it("puts what needs attention first under both sorts", () => {
    const update = makeItem("a/update", { name: "Zed", status: "updateAvailable", activeUsers: 0 });
    const popular = makeItem("a/popular", { name: "Alpha", activeUsers: 50 });
    expect([popular, update].sort(compareCards("used")).map((item) => item.name)).toEqual(["Zed", "Alpha"]);
    expect([popular, update].sort(compareCards("name")).map((item) => item.name)).toEqual(["Zed", "Alpha"]);
  });

  it("counts a group's packages, installs, and updates", () => {
    expect(groupSummary(fixtureState.items.filter((item) => item.namespace === "official"))).toEqual({ total: 5, installed: 4, updates: 1 });
  });

  it("shows a page and counts the rest", () => {
    expect(page([1, 2, 3], 2)).toEqual({ visible: [1, 2], hidden: 1 });
    expect(page([1], 5)).toEqual({ visible: [1], hidden: 0 });
  });

  it("pages only the long tail, and keeps a revealed space on the page", () => {
    const tail = ["t1", "t2", "t3"].map((namespace): Space => ({ namespace, label: namespace, tier: 5, items: [] }));
    const head: Space = { namespace: "official", label: "Official", tier: 2, items: [] };
    expect(pagedSpaces([head, ...tail], 1, null)).toEqual({ visible: [head, tail[0]], hidden: 2 });
    expect(pagedSpaces([head, ...tail], 1, "t3")).toEqual({ visible: [head, tail[0], tail[2]], hidden: 1 });
  });

  it("names spaces the way a person thinks of them", () => {
    expect(spaceLabel("me", [], identity)).toBe("My space");
    expect(spaceLabel("official", [], identity)).toBe("Official");
    expect(spaceLabel("zeta", [], identity)).toBe("Zeta Team");
    expect(spaceLabel("data-team", [makeItem("data-team/x", { name: "X", teamName: "Data Team" })], null)).toBe("Data Team");
    expect(spaceLabel("nobody", [], null)).toBe("nobody");
  });
});
