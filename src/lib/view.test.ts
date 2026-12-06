import { describe, expect, it } from "vitest";
import type { BundleState } from "../ipc/schemas";
import { spaceTiers } from "./feed";
import { onboardingOffer, starterKitBundles } from "./onboarding";
import { searchDocs } from "./search";
import type { CatalogTab } from "./tabs";
import { fixtureState, makeItem } from "./testing";
import { matchesLabel, tabView, viewSize } from "./view";

const state = fixtureState;
const tiers = spaceTiers(state.items, state.identity);
const docs = searchDocs(state.items, (namespace) => tiers.get(namespace) ?? 5);
const kits = starterKitBundles(state);

function view(tab: CatalogTab, query = ""): ReturnType<typeof tabView> {
  return tabView({ tab, query, sort: "used", items: state.items, bundles: state.bundles, kits, docs, tiers, identity: state.identity });
}

describe("tabView", () => {
  it("lists Installed flat, what needs attention first", () => {
    const installed = view("installed");
    expect(installed.kind === "installed" ? installed.items.map((item) => item.id) : null).toEqual([
      "official/legacy-style",
      "official/meeting-notes",
      "official/retired",
      "data-team/warehouse",
      "official/publish",
      "acme/draft"
    ]);
  });

  it("groups Skills by space, my team's first", () => {
    const skills = view("skills");
    expect(skills.kind === "spaces" ? skills.spaces.map((space) => [space.namespace, space.items.length]) : null).toEqual([
      ["data-team", 2],
      ["official", 5],
      ["acme", 1]
    ]);
    expect(viewSize(skills)).toBe(8);
  });

  it("searches flat across every space of the tab", () => {
    const results = view("mcp", "warehouse");
    expect(results.kind === "search" ? results.matches.map((item) => item.id) : null).toEqual(["data-team/warehouse"]);
    expect(matchesLabel(results, "warehouse")).toBe("1 match");
    expect(matchesLabel(results, "")).toBeNull();
  });

  it("offers close matches only when few packages matched every word", () => {
    const results = view("skills", "meeting review");
    expect(results.kind === "search" ? [results.matches.length, results.close.map((item) => item.id)] : null).toEqual([0, ["official/meeting-notes", "official/review"]]);
    expect(matchesLabel(results, "meeting review")).toBe("0 matches and 2 close");
  });

  it("filters bundles and starter kits by every word", () => {
    const bundles = view("bundles", "starter data");
    expect(bundles.kind === "bundles" ? [bundles.kits.length, bundles.bundles.length] : null).toEqual([1, 1]);
    expect(viewSize(view("bundles", "nothing like it"))).toBe(0);
  });
});

describe("onboarding", () => {
  const [starter] = state.bundles;
  if (starter === undefined) {
    throw new Error("The fixture needs a bundle.");
  }
  const onboarding: BundleState = { ...starter, id: "official/onboarding", namespace: "official", bundleId: "onboarding", name: "Onboarding" };
  const fresh = { ...state, items: state.items.map((item) => ({ ...item, status: "available" as const })), bundles: [...state.bundles, onboarding] };

  it("labels each team's starter kit", () => {
    expect(kits.map((kit) => kit.label)).toEqual(["Starter kit · Data Team"]);
  });

  it("offers the onboarding bundle first, then starter kits, to someone with nothing installed", () => {
    expect(onboardingOffer(fresh).map((offer) => [offer.bundle.id, offer.label])).toEqual([
      ["official/onboarding", "Recommended to start"],
      ["data-team/starter", "Starter kit · Data Team"]
    ]);
  });

  it("offers nothing once something is installed", () => {
    expect(onboardingOffer(state)).toEqual([]);
    expect(onboardingOffer({ ...fresh, items: [makeItem("official/x", { name: "X", status: "installed" })] })).toEqual([]);
  });
});
