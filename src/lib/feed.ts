import type { AppIdentity, CatalogItem, ItemStatus } from "../ipc/schemas";
import { isInstalled } from "./marketplace";

/**
 * Why a space (a marketplace namespace) sits where it does; lower tiers come
 * first. 0: one of the person's teams. 1: something in it was shared with
 * them. 2: the official space. 3: their own space. 4: they have something
 * installed from it. 5: everything else.
 */
export type SpaceTier = 0 | 1 | 2 | 3 | 4 | 5;

/** One space's section of a tab, with its items in card order. */
export type Space = Readonly<{ namespace: string; label: string; tier: SpaceTier; items: readonly CatalogItem[] }>;

/** The numbers a group's header shows. */
export type GroupSummary = Readonly<{ total: number; installed: number; updates: number }>;

export type CardSort = "used" | "name";

/** Cards an expanded group shows before **Show all**. */
export const GROUP_PAGE = 12;
/** Groups of the long tail (tier 5) shown before **Show more spaces**. */
export const SPACE_PAGE = 30;
/** Search results shown before **Show more**. */
export const RESULT_PAGE = 60;

/** Why a space sits where it does. `items` are all of the space's items, from every tab. */
export function spaceTier(namespace: string, items: readonly CatalogItem[], identity: AppIdentity | null): SpaceTier {
  if (identity?.teams.some((team) => team.namespace === namespace) === true) {
    return 0;
  }
  if (items.some((item) => item.marketplace?.sharedWithYou === true)) {
    return 1;
  }
  if (namespace === "official") {
    return 2;
  }
  if (identity?.namespace === namespace) {
    return 3;
  }
  return items.some((item) => isInstalled(item.status)) ? 4 : 5;
}

/** Every namespace's tier, computed from all items so a tab never changes a space's place. */
export function spaceTiers(items: readonly CatalogItem[], identity: AppIdentity | null): ReadonlyMap<string, SpaceTier> {
  const tiers = new Map<string, SpaceTier>();
  for (const [namespace, members] of byNamespace(items)) {
    tiers.set(namespace, spaceTier(namespace, members, identity));
  }
  return tiers;
}

/** How a space's header reads: "My space", the team's name, "Official", or the namespace itself. */
export function spaceLabel(namespace: string, items: readonly CatalogItem[], identity: AppIdentity | null): string {
  if (identity?.namespace === namespace) {
    return "My space";
  }
  if (namespace === "official") {
    return "Official";
  }
  return identity?.teams.find((entry) => entry.namespace === namespace)?.displayName ?? teamNameOf(items) ?? namespace;
}

/** The team name the catalog gives any of a space's packages. */
function teamNameOf(items: readonly CatalogItem[]): string | null {
  for (const item of items) {
    const name = item.marketplace?.teamName ?? null;
    if (name !== null) {
      return name;
    }
  }
  return null;
}

function byNamespace(items: readonly CatalogItem[]): ReadonlyMap<string, readonly CatalogItem[]> {
  const grouped = new Map<string, CatalogItem[]>();
  for (const item of items) {
    const members = grouped.get(item.namespace);
    if (members === undefined) {
      grouped.set(item.namespace, [item]);
    } else {
      members.push(item);
    }
  }
  return grouped;
}

function activeUsers(item: CatalogItem): number {
  return item.marketplace?.activeUsers ?? 0;
}

/**
 * `items` (one tab's) grouped by space in page order: by tier, then by name,
 * except the long tail, which puts the space whose most-used package has the
 * most active users first. Cards inside follow {@link compareCards}.
 */
export function rankSpaces(items: readonly CatalogItem[], tiers: ReadonlyMap<string, SpaceTier>, identity: AppIdentity | null, sort: CardSort): readonly Space[] {
  const compare = compareCards(sort);
  const spaces = [...byNamespace(items)].map(([namespace, members]): Space => ({
    namespace,
    label: spaceLabel(namespace, members, identity),
    tier: tiers.get(namespace) ?? 5,
    items: [...members].sort(compare)
  }));
  const mostUsed = (space: Space): number => Math.max(0, ...space.items.map(activeUsers));
  return spaces.sort((left, right) => {
    if (left.tier !== right.tier) {
      return left.tier - right.tier;
    }
    if (left.tier === 5 && mostUsed(left) !== mostUsed(right)) {
      return mostUsed(right) - mostUsed(left);
    }
    return left.label.localeCompare(right.label);
  });
}

/** The spaces that start expanded: tier 0, or the first space when there is no tier 0. */
export function defaultExpanded(spaces: readonly Space[]): ReadonlySet<string> {
  const teams = spaces.filter((space) => space.tier === 0).map((space) => space.namespace);
  const first = spaces[0];
  return new Set(teams.length > 0 || first === undefined ? teams : [first.namespace]);
}

/** Statuses a person should look at first. */
const ATTENTION: readonly ItemStatus[] = ["updateAvailable", "partiallyInstalled", "missing", "removed"];

/** Card order: what needs attention first, then most used (then name) or by name. */
export function compareCards(sort: CardSort): (left: CatalogItem, right: CatalogItem) => number {
  return (left, right) => {
    const attention = Number(ATTENTION.includes(right.status)) - Number(ATTENTION.includes(left.status));
    if (attention !== 0) {
      return attention;
    }
    if (sort === "used" && activeUsers(left) !== activeUsers(right)) {
      return activeUsers(right) - activeUsers(left);
    }
    return left.name.localeCompare(right.name);
  };
}

export function groupSummary(items: readonly CatalogItem[]): GroupSummary {
  return {
    total: items.length,
    installed: items.filter((item) => isInstalled(item.status)).length,
    updates: items.filter((item) => item.status === "updateAvailable" || item.status === "partiallyInstalled").length
  };
}

/** The first `shown` of `list`, and how many more wait behind **Show more**. */
export function page<T>(list: readonly T[], shown: number): Readonly<{ visible: readonly T[]; hidden: number }> {
  return { visible: list.slice(0, shown), hidden: Math.max(0, list.length - shown) };
}

/**
 * The spaces a tab shows: every space up to the long tail, then the tail
 * `tailShown` at a time. `reveal` keeps a space a link asked for on the page
 * even when it sits beyond the shown tail.
 */
export function pagedSpaces(spaces: readonly Space[], tailShown: number, reveal: string | null): Readonly<{ visible: readonly Space[]; hidden: number }> {
  const head = spaces.filter((space) => space.tier < 5);
  const tail = spaces.filter((space) => space.tier === 5);
  const shownTail = tail.slice(0, tailShown);
  const revealed = tail.slice(tailShown).filter((space) => space.namespace === reveal);
  return { visible: [...head, ...shownTail, ...revealed], hidden: Math.max(0, tail.length - tailShown - revealed.length) };
}
