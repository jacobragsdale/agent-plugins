import type { CatalogItem } from "../ipc/schemas";
import type { SpaceTier } from "./feed";

/** One package with its fields already normalized, plus its space's tier. Built once per state, not per keystroke. */
export type SearchDoc = Readonly<{
  item: CatalogItem;
  name: string;
  packageId: string;
  /** The words of the name and of the package id, for whole-word and prefix points. */
  words: readonly string[];
  tags: readonly string[];
  /** Namespace, publisher, and team name. */
  space: string;
  description: string;
  tier: SpaceTier;
}>;

export type SearchResults = Readonly<{ matches: readonly CatalogItem[]; close: readonly CatalogItem[] }>;

const MAX_WORDS = 8;
const MAX_CLOSE = 20;
const EXACT_BONUS = 20;

/** NFKD, combining marks dropped, lowercase, every run of non-letters-or-digits one space, trimmed: `PR_Review` reads as `pr review`. */
export function normalize(text: string): string {
  return text
    .normalize("NFKD")
    .replace(/\p{M}/gu, "")
    .toLowerCase()
    .replace(/[^\p{L}\p{N}]+/gu, " ")
    .trim();
}

const SUFFIXES = ["ing", "es", "ed", "s"] as const;
const MIN_STEM = 4;

/**
 * The word without the first of `ing`, `es`, `ed`, `s` it ends with that
 * leaves at least four characters, or null: `reviewing` → `review`,
 * `notes` → `note`, `string` → null.
 * ponytail: a naive suffix rule with a known ceiling; replace it with a real
 * stemmer, or move ranking to the server's catalog search, when it misses.
 */
export function stem(word: string): string | null {
  for (const suffix of SUFFIXES) {
    if (word.endsWith(suffix) && word.length - suffix.length >= MIN_STEM) {
      return word.slice(0, -suffix.length);
    }
  }
  return null;
}

export function searchDocs(items: readonly CatalogItem[], tierOf: (namespace: string) => SpaceTier): readonly SearchDoc[] {
  return items.map((item) => {
    const name = normalize(item.name);
    const packageId = normalize(item.packageId);
    return {
      item,
      name,
      packageId,
      words: [...name.split(" "), ...packageId.split(" ")].filter((word) => word.length > 0),
      tags: item.tags.map(normalize),
      space: normalize([item.namespace, item.marketplace?.publisher ?? "", item.marketplace?.teamName ?? ""].join(" ")),
      description: normalize(item.description),
      tier: tierOf(item.namespace)
    };
  });
}

/** The best points one form of a query word earns against one package. */
function formPoints(doc: SearchDoc, form: string): number {
  if (doc.words.includes(form)) {
    return 10;
  }
  if (doc.words.some((word) => word.startsWith(form))) {
    return 8;
  }
  if (doc.tags.includes(form)) {
    return 6;
  }
  if (doc.name.includes(form) || doc.packageId.includes(form)) {
    return 5;
  }
  if (doc.tags.some((tag) => tag.includes(form)) || doc.space.includes(form)) {
    return 3;
  }
  return doc.description.includes(form) ? 1 : 0;
}

function wordPoints(doc: SearchDoc, word: string): number {
  const stemmed = stem(word);
  return Math.max(formPoints(doc, word), stemmed === null ? 0 : formPoints(doc, stemmed));
}

type Scored = Readonly<{ doc: SearchDoc; score: number; matched: number }>;

/** Words matched, then score, then the space's tier, then active users, then name. */
function compareScored(left: Scored, right: Scored): number {
  const differences = [
    right.matched - left.matched,
    right.score - left.score,
    left.doc.tier - right.doc.tier,
    (right.doc.item.marketplace?.activeUsers ?? 0) - (left.doc.item.marketplace?.activeUsers ?? 0)
  ];
  return differences.find((difference) => difference !== 0) ?? left.doc.item.name.localeCompare(right.doc.item.name);
}

/**
 * Packages that hold every word of `query`, best first, and, for a query of
 * two or more words, close matches that hold at least half of them.
 */
export function searchItems(docs: readonly SearchDoc[], query: string): SearchResults {
  const whole = normalize(query);
  const words = whole
    .split(" ")
    .filter((word) => word.length > 0)
    .slice(0, MAX_WORDS);
  if (words.length === 0) {
    return { matches: [], close: [] };
  }
  const needed = Math.ceil(words.length / 2);
  const matches: Scored[] = [];
  const close: Scored[] = [];
  for (const doc of docs) {
    let score = 0;
    let matched = 0;
    for (const word of words) {
      const points = wordPoints(doc, word);
      score += points;
      matched += points > 0 ? 1 : 0;
    }
    if (matched === words.length) {
      matches.push({ doc, score: score + (whole === doc.name || whole === doc.packageId ? EXACT_BONUS : 0), matched });
    } else if (words.length > 1 && matched >= needed) {
      close.push({ doc, score, matched });
    }
  }
  return {
    matches: matches.sort(compareScored).map((entry) => entry.doc.item),
    close: close
      .sort(compareScored)
      .slice(0, MAX_CLOSE)
      .map((entry) => entry.doc.item)
  };
}

/** Whether every word of `query` appears somewhere in `text`, both normalized: for bundles. */
export function matchesAllWords(text: string, query: string): boolean {
  const haystack = normalize(text);
  return normalize(query)
    .split(" ")
    .filter((word) => word.length > 0)
    .every((word) => haystack.includes(word));
}
