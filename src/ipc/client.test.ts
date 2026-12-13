import { describe, expect, it } from "vitest";
import fixture from "./fixtures/app-state.json";
import { isIpcError, isScheduledSync, isStateRevision, normalizeState } from "./client";
import { appStateSchema, ipcErrorSchema, scheduledSyncSchema, stateRevisionSchema } from "./schemas";
import type { AppState, TrustTier } from "./types";
import { fixtureState } from "../lib/testing";

/** A tier this window doesn't know, as a newer backend might send. */
// eslint-disable-next-line @typescript-eslint/no-unsafe-type-assertion -- the point is a value outside the type.
const UNKNOWN_TIER = "partner-remote" as TrustTier;

function withUnknownTier(state: AppState): AppState {
  const tier = UNKNOWN_TIER;
  return {
    ...state,
    items: state.items.map((item) => ({ ...item, trustTier: item.trustTier === null ? null : tier, connectors: item.connectors.map((connector) => ({ ...connector, trustTier: tier })) }))
  };
}

describe("isIpcError", () => {
  const cases: readonly unknown[] = [
    { kind: "offline", message: "You're offline." },
    { kind: "bug", message: "index out of bounds", detail: "at planner.rs:12" },
    { kind: "locked", message: "A file is in use.", detail: "", extra: true },
    { kind: "nope", message: "Unknown kind." },
    { kind: "offline", message: "" },
    { kind: "offline", message: "Null detail.", detail: null },
    { kind: "offline" },
    "os error 32",
    null,
    new Error("boom")
  ];

  it("accepts exactly what the zod schema accepts", () => {
    for (const value of cases) {
      expect(isIpcError(value), JSON.stringify(value)).toBe(ipcErrorSchema.safeParse(value).success);
    }
  });
});

describe("isScheduledSync", () => {
  it("accepts an update and a typed failure, as the schema does", () => {
    const updated = { kind: "updated", state: fixture };
    const failed = { kind: "failed", error: { kind: "offline", message: "You're offline." } };
    for (const value of [updated, failed]) {
      expect(isScheduledSync(value)).toBe(true);
      expect(scheduledSyncSchema.safeParse(value).success).toBe(true);
    }
  });

  it("rejects payloads the window could not use", () => {
    for (const value of [null, {}, { kind: "updated" }, { kind: "updated", state: {} }, { kind: "failed", error: "offline" }, { kind: "other", state: fixture }]) {
      expect(isScheduledSync(value), JSON.stringify(value)).toBe(false);
    }
  });
});

describe("isStateRevision", () => {
  it("matches the schema", () => {
    for (const value of [0, 42, -1, 1.5, "3", null]) {
      expect(isStateRevision(value), JSON.stringify(value)).toBe(stateRevisionSchema.safeParse(value).success);
    }
  });
});

describe("normalizeState", () => {
  it("returns the very same state when every tier is known", () => {
    expect(normalizeState(fixtureState)).toBe(fixtureState);
  });

  it("reads an unknown trust tier as local, like the schema", () => {
    const raw = withUnknownTier(fixtureState);
    const normalized = normalizeState(raw);
    const parsed = appStateSchema.parse(raw);
    expect(normalized.items.map((item) => item.trustTier)).toEqual(parsed.items.map((item) => item.trustTier));
    expect(normalized.items.flatMap((item) => item.connectors.map((connector) => connector.trustTier))).toEqual(
      parsed.items.flatMap((item) => item.connectors.map((connector) => connector.trustTier))
    );
    expect(normalized.items.some((item) => item.connectors.length > 0)).toBe(true);
  });
});
