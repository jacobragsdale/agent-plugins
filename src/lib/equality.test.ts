import { describe, expect, it } from "vitest";
import { catalogItemsEqual, jsonEqual } from "./equality";
import { fixtureState, makeConnector, makeItem } from "./testing";

function clone<T>(value: T): T {
  return structuredClone(value);
}

describe("catalogItemsEqual", () => {
  it("treats a fresh copy of every fixture package as unchanged", () => {
    for (const item of fixtureState.items) {
      expect(catalogItemsEqual(item, clone(item))).toBe(true);
    }
  });

  it("notices a change anywhere in a package, however deep", () => {
    const item = makeItem("data-team/warehouse", { name: "Warehouse", connectors: [makeConnector({})] });
    expect(catalogItemsEqual(item, { ...item, status: "installed" })).toBe(false);
    expect(catalogItemsEqual(item, { ...item, tags: [...item.tags, "sql"] })).toBe(false);
    expect(catalogItemsEqual(item, { ...item, connectors: [makeConnector({ installedApps: ["Cursor"] })] })).toBe(false);
    expect(catalogItemsEqual(item, { ...item, marketplace: null })).toBe(false);
    expect(catalogItemsEqual(item, { ...item, deprecated: { replacedBy: null, message: null } })).toBe(false);
  });

  it("agrees with comparing JSON text on every pair of fixture packages", () => {
    for (const left of fixtureState.items) {
      for (const right of fixtureState.items) {
        expect(catalogItemsEqual(left, right)).toBe(JSON.stringify(left) === JSON.stringify(right));
      }
    }
  });
});

describe("jsonEqual", () => {
  it("compares primitives by value", () => {
    expect(jsonEqual(1, 1)).toBe(true);
    expect(jsonEqual("a", "a")).toBe(true);
    expect(jsonEqual(null, null)).toBe(true);
    expect(jsonEqual(1, "1")).toBe(false);
    expect(jsonEqual(null, {})).toBe(false);
    expect(jsonEqual(0, false)).toBe(false);
  });

  it("ignores key order but not missing or extra keys", () => {
    expect(jsonEqual({ a: 1, b: [1, 2] }, { b: [1, 2], a: 1 })).toBe(true);
    expect(jsonEqual({ a: 1 }, { a: 1, b: 2 })).toBe(false);
    expect(jsonEqual({ a: 1, b: 2 }, { a: 1 })).toBe(false);
    expect(jsonEqual({ a: undefined }, { b: undefined })).toBe(false);
  });

  it("tells arrays from objects and compares them in order", () => {
    expect(jsonEqual([], {})).toBe(false);
    expect(jsonEqual({}, [])).toBe(false);
    expect(jsonEqual([1, 2], [2, 1])).toBe(false);
    expect(jsonEqual([1, 2], [1, 2, 3])).toBe(false);
    expect(jsonEqual([{ a: [null] }], [{ a: [null] }])).toBe(true);
  });
});
