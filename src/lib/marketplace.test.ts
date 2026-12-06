import { describe, expect, it } from "vitest";
import fixture from "../ipc/fixtures/app-state.json";
import { appStateSchema, itemStatusSchema } from "../ipc/schemas";
import type { BundleState, CatalogItem, ItemStatus } from "../ipc/schemas";
import {
  appsFor,
  appsPhrase,
  bundlePath,
  bundleSummary,
  cardDomId,
  coworkFileName,
  isInstalled,
  linkAction,
  listPhrase,
  packagePath,
  partCounts,
  portalUrl,
  resolveLink,
  unusableReason,
  usageLines
} from "./marketplace";

const state = appStateSchema.parse(fixture);

function bundle(members: readonly string[]): BundleState {
  return {
    id: "data-team/kit",
    namespace: "data-team",
    bundleId: "kit",
    name: "Kit",
    description: "",
    members,
    composition: { skills: members.length, mcpServers: 0 },
    updatedAt: "2026-09-20T12:00:00Z",
    restricted: false,
    sharedWithYou: false
  };
}

function withStatus(id: string, status: ItemStatus): CatalogItem {
  const item = state.items.find((candidate) => candidate.id === id);
  if (item === undefined) {
    throw new Error(`fixture has no ${id}`);
  }
  return { ...item, status };
}

describe("links", () => {
  it("never uninstalls from a link", () => {
    for (const status of itemStatusSchema.options) {
      expect(["install", "installed"]).toContain(linkAction(status));
    }
    expect(linkAction("installed")).toBe("installed");
    expect(linkAction("updateAvailable")).toBe("install");
    expect(linkAction("conflict")).toBe("install");
  });

  it("finds a package, one of its parts, or a bundle", () => {
    expect(resolveLink({ kind: "install", namespace: "official", id: "publish", component: null }, state)).toMatchObject({ kind: "item", componentId: null });
    expect(resolveLink({ kind: "install", namespace: "data-team", id: "warehouse", component: "nope" }, state)).toBeNull();
    expect(resolveLink({ kind: "install", namespace: "data-team", id: "warehouse", component: "query" }, state)).toMatchObject({ kind: "item", componentId: "query" });
    const withBundle = { ...state, bundles: [bundle(["official/publish", "gone/thing"])] };
    const found = resolveLink({ kind: "install", namespace: "data-team", id: "kit", component: null }, withBundle);
    expect(found?.kind === "bundle" ? found.members.map((item) => item.id) : null).toEqual(["official/publish"]);
    expect(resolveLink({ kind: "install", namespace: "data-team", id: "kit", component: "x" }, withBundle)).toBeNull();
  });

  it("reports a miss so the window can check for it first", () => {
    expect(resolveLink({ kind: "open", namespace: "nobody", id: "nothing", component: null }, state)).toBeNull();
  });

  it("gives every card an id a link can scroll to", () => {
    expect(cardDomId("data-team/warehouse")).toBe("card-data-team_warehouse");
    expect(cardDomId("data-team")).not.toBe(cardDomId("data-team/x"));
  });
});

describe("portal paths", () => {
  it("points at the package and bundle pages the portal serves", () => {
    expect(packagePath({ namespace: "data-team", packageId: "warehouse" })).toBe("/p/data-team/warehouse");
    expect(bundlePath({ namespace: "data-team", bundleId: "starter" })).toBe("/b/data-team/starter");
    expect(portalUrl("https://marketplace.contoso.internal/", "/teams")).toBe("https://marketplace.contoso.internal/teams");
  });

  it("names a Cowork export the way the portal does", () => {
    expect(coworkFileName("data-team/starter")).toBe("data-team-starter-cowork.zip");
  });
});

describe("bundleSummary", () => {
  it("offers Install all, then the rest, then Uninstall all", () => {
    const kit = bundle(["official/review", "data-team/charts"]);
    expect(bundleSummary(kit, [withStatus("official/review", "available"), withStatus("data-team/charts", "available")]).action).toBe("install");
    const partly = bundleSummary(kit, [withStatus("official/review", "installed"), withStatus("data-team/charts", "available")]);
    expect([partly.action, partly.installed, partly.members.length]).toEqual(["installRest", 1, 2]);
    expect(bundleSummary(kit, [withStatus("official/review", "updateAvailable"), withStatus("data-team/charts", "installed")]).action).toBe("installed");
  });

  it("counts members this person can't see without offering them", () => {
    const summary = bundleSummary(bundle(["official/review", "hidden/one", "hidden/two"]), [withStatus("official/review", "available")]);
    expect([summary.members.length, summary.missing]).toEqual([1, 2]);
    expect(bundleSummary(bundle(["hidden/one"]), state.items).action).toBe("empty");
  });
});

describe("words and apps", () => {
  it("calls an MCP server by that name", () => {
    expect(partCounts(withStatus("data-team/warehouse", "installed").components)).toEqual(["1 skill", "1 MCP server"]);
  });

  it("counts every status but available and a conflict as installed", () => {
    expect(itemStatusSchema.options.filter((status) => !isInstalled(status))).toEqual(["available", "conflict"]);
  });

  it("lists names and apps in plain words", () => {
    expect(listPhrase(["Cursor"])).toBe("Cursor");
    expect(listPhrase(["Cursor", "Claude Code", "Codex"])).toBe("Cursor, Claude Code and Codex");
    expect(appsPhrase([])).toBe("the AI apps Agent Plugins finds");
  });

  it("names only the apps that get an item, and says why when none can", () => {
    const publish = withStatus("official/publish", "available");
    expect(appsFor(publish, state.agentProfiles)).toEqual(["pi"]);
    expect(unusableReason(publish)).toBeNull();
    const desktopOnly: CatalogItem = {
      ...publish,
      compatibility: [{ componentId: "publish", targetId: "claude-desktop", capability: { level: "unsupported", reason: "Claude Desktop takes skills only from claude.ai." } }]
    };
    expect(appsFor(desktopOnly, state.agentProfiles)).toEqual([]);
    expect(unusableReason(desktopOnly)).toBe("Claude Desktop takes skills only from claude.ai.");
  });

  it("says how to use a new skill in each app that got it", () => {
    const publish = withStatus("official/publish", "installed");
    expect(usageLines(publish, state.agentProfiles)).toEqual(["In pi: start a new session and type /skill:official-publish."]);
  });
});
