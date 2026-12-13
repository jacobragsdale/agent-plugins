import type { CatalogItem } from "../ipc/types";

type JsonRecord = Readonly<Record<string, unknown>>;

function isRecord(value: unknown): value is JsonRecord {
  return typeof value === "object" && value !== null;
}

function arraysEqual(left: readonly unknown[], right: readonly unknown[]): boolean {
  if (left.length !== right.length) {
    return false;
  }
  for (let index = 0; index < left.length; index += 1) {
    if (!jsonEqual(left[index], right[index])) {
      return false;
    }
  }
  return true;
}

/**
 * Walks the keys in place instead of collecting them, so comparing allocates
 * nothing. IPC payloads are plain objects, whose only enumerable keys are
 * their own: every key of each side present in the other means the same keys.
 */
function recordsEqual(left: JsonRecord, right: JsonRecord): boolean {
  for (const key in left) {
    if (!(key in right) || !jsonEqual(left[key], right[key])) {
      return false;
    }
  }
  for (const key in right) {
    if (!(key in left)) {
      return false;
    }
  }
  return true;
}

/**
 * Deep equality for JSON-shaped values: primitives, arrays, and plain
 * objects, whatever order their keys come in. It stops at the first
 * difference and allocates nothing, unlike comparing two `JSON.stringify`
 * strings, which builds both in full every time.
 */
export function jsonEqual(left: unknown, right: unknown): boolean {
  if (left === right) {
    return true;
  }
  if (!isRecord(left) || !isRecord(right)) {
    return false;
  }
  const leftArray = Array.isArray(left);
  if (leftArray !== Array.isArray(right)) {
    return false;
  }
  return leftArray && Array.isArray(right) ? arraysEqual(left, right) : recordsEqual(left, right);
}

/** Whether a reload left a package exactly as it was, so its card can keep the old object and skip a render. */
export function catalogItemsEqual(left: CatalogItem, right: CatalogItem): boolean {
  return jsonEqual(left, right);
}
