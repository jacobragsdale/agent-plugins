import { confirm } from "@tauri-apps/plugin-dialog";
import { describe, expect, it, vi } from "vitest";
import fixture from "../ipc/fixtures/app-state.json";
import { appStateSchema, itemStatusSchema } from "../ipc/schemas";
import type { AppState, CatalogItem } from "../ipc/schemas";
import {
  commandForStatus,
  componentLabel,
  detectionUnsure,
  failuresError,
  hasDetectedAgent,
  itemCommand,
  itemCommandArgs,
  outcomeNotice,
  packageName,
  primaryActionColor,
  primaryActionLabel,
  reportNotice,
  reviewLinkInstall,
  reviewReset,
  shownDigests,
  statusColor,
  statusLabel,
  uninstalledNotice
} from "./status";

vi.mock("@tauri-apps/plugin-dialog", () => ({ confirm: vi.fn(() => Promise.resolve(true)) }));

const state = appStateSchema.parse(fixture);
const statuses = itemStatusSchema.options;
type Report = AppState["autoUpdateReport"];
const quietReport: Report = { updatedItems: [], failedItems: [], restoredItems: [], repairedItems: [], extendedItems: [], releasedItems: [], stillPulled: [], removedItems: [] };

function item(id: string): CatalogItem {
  const found = state.items.find((candidate) => candidate.id === id);
  if (found === undefined) {
    throw new Error(`fixture has no ${id}`);
  }
  return found;
}

describe("status labels", () => {
  it("uses plain, sentence-case words for every status", () => {
    for (const status of statuses) {
      const label = statusLabel(status);
      expect(label).toMatch(/^[A-Z][a-z ]+$/);
      expect(label).not.toMatch(/conflict|upstream|unmanaged|modified/i);
    }
  });

  it("names MCP servers as MCP servers, never connectors", () => {
    expect(componentLabel("mcpServer")).toBe("MCP server");
    expect(componentLabel("skill")).toBe("Skill");
    expect(componentLabel("plugin")).toBeNull();
  });

  it("offers an action label for every status", () => {
    for (const status of statuses) {
      expect(primaryActionLabel(status).length).toBeGreaterThan(0);
    }
  });

  it("offers only Uninstall for a package whose files are missing", () => {
    expect(statusLabel("missing")).toBe("Restoring on next check");
    expect(statusColor("missing")).not.toBe("red");
    expect(primaryActionLabel("missing")).toBe("Uninstall");
    expect(primaryActionColor("missing")).toBe("red");
    expect(commandForStatus("missing")).toBe("uninstall_item");
  });

  it("maps each status to its command", () => {
    expect(Object.fromEntries(statuses.map((status) => [status, commandForStatus(status)]))).toEqual({
      available: "install_item",
      installed: "uninstall_item",
      updateAvailable: "install_item",
      removed: "uninstall_item",
      conflict: "replace_item",
      partiallyInstalled: "install_item",
      missing: "uninstall_item"
    });
  });
});

describe("itemCommand", () => {
  it("uninstalls a package whose files are missing, without asking", () => {
    expect(itemCommand(item("official/meeting-notes"), undefined)).toMatchObject({ command: "uninstall_item", review: null, trustApproved: false });
  });

  it("asks before uninstalling a package that can never be installed again", () => {
    expect(itemCommand(item("official/retired"), undefined)?.review).not.toBeNull();
    expect(itemCommand(item("official/publish"), undefined)?.review).toBeNull();
  });

  it("asks before replacing files Agent Plugins didn't write", () => {
    expect(itemCommand(item("data-team/charts"), undefined)).toMatchObject({ command: "replace_item", verb: "replace" });
  });

  it("carries the MCP approval of the part that needs it", () => {
    expect(itemCommand(item("data-team/warehouse"), "query")).toMatchObject({ command: "install_item", trustApproved: true });
    expect(itemCommand(item("data-team/warehouse"), "sql-style")).toMatchObject({ command: "uninstall_item", trustApproved: false });
  });

  it("ignores a part the package does not have", () => {
    expect(itemCommand(item("official/publish"), "no-such-part")).toBeNull();
  });

  it("names a package by its canonical id, and one part by its component", () => {
    expect(itemCommandArgs(item("data-team/warehouse"), "query", { trustApproved: true })).toEqual({ id: "data-team/warehouse", componentId: "query", trustApproved: true });
    expect(itemCommandArgs(item("official/publish"), undefined, {})).toEqual({ id: "official/publish" });
    expect(shownDigests([item("official/publish")])).toEqual({ "official/publish": "0".repeat(64) });
  });
});

describe("background report", () => {
  it("falls back to the id for a package the window no longer lists", () => {
    expect(packageName(state.items, "official/publish")).toBe("Publish");
    expect(packageName(state.items, "gone/package")).toBe("gone/package");
  });

  it("reports the packages a background sync updated", () => {
    const autoUpdateReport: Report = { ...quietReport, updatedItems: [{ id: "official/publish", toVersion: "1.4.0" }] };
    expect(reportNotice({ ...state, notifications: [], autoUpdateReport })).toEqual({ text: "Updated Publish to 1.4.0.", folder: null });
  });

  it("says an edited skill was backed up and restored, with the backup to open", () => {
    const notice = reportNotice({ ...state, notifications: [], autoUpdateReport: { ...quietReport, restoredItems: [{ name: "Review", backupPaths: ["C:\\backups\\official-review"] }] } });
    expect(notice).toEqual({
      text: "Review was edited on this computer, so Agent Plugins backed up the edited copy and restored the published version. The backup is in C:\\backups\\official-review.",
      folder: "C:\\backups\\official-review"
    });
    const two = reportNotice({
      ...state,
      notifications: [],
      autoUpdateReport: {
        ...quietReport,
        restoredItems: [
          { name: "A", backupPaths: [] },
          { name: "B", backupPaths: [] }
        ]
      }
    });
    expect(two?.text).toBe("A, B were edited on this computer, so Agent Plugins backed up the edited copies and restored the published version.");
  });

  it("says why a package was removed from this PC, then the marketplace's news", () => {
    expect(reportNotice({ ...state, notifications: [], autoUpdateReport: { ...quietReport, removedItems: ["Old helper"] } })?.text).toBe(
      "Removed Old helper: its publisher or an admin pulled it from every PC."
    );
    expect(reportNotice({ ...state, autoUpdateReport: { ...quietReport, removedItems: ["A", "B"] } })?.text).toBe(
      "Removed A, B: their publishers or an admin pulled them from every PC. Dana suggested a change to Warehouse."
    );
  });

  it("stays quiet about repairs and updates the next sync retries", () => {
    const quiet: Report = { ...quietReport, failedItems: [{ id: "data-team/warehouse", message: "locked" }], repairedItems: ["Publish"], extendedItems: ["Charts"], releasedItems: ["Review"] };
    expect(reportNotice({ ...state, notifications: [], autoUpdateReport: quiet })).toBeNull();
  });

  it("summarizes batch failures by name", () => {
    const error = failuresError("uninstall", [{ id: "data-team/warehouse", message: "Access is denied. (os error 5)" }], state.items, "Data starter kit");
    expect(error.summary).toBe("Couldn't uninstall 1 package from Data starter kit: Warehouse.");
    expect(error.detail).toBe("data-team/warehouse: Access is denied. (os error 5)");
  });
});

describe("uninstalledNotice", () => {
  it("says which MCP server settings stay saved, never their values", () => {
    const warehouse = item("data-team/warehouse");
    const [connector] = warehouse.connectors;
    if (connector === undefined) {
      throw new Error("the fixture's warehouse has an MCP server");
    }
    const environment = [
      { name: "DB_TOKEN", isSet: true, required: true, secret: true, description: null, helpUrl: null },
      { name: "DB_URL", isSet: false, required: false, secret: false, description: null, helpUrl: null }
    ];
    const withSettings = { ...warehouse, connectors: [{ ...connector, environment }] };
    expect(uninstalledNotice(withSettings, undefined, "Backed up to", { backupPaths: [], warnings: [] })?.text).toBe(
      "DB_TOKEN stays saved for your account, in case you install it again. Remove it in your account's environment variables if you no longer need it."
    );
    expect(uninstalledNotice({ ...warehouse, connectors: [] }, undefined, "Backed up to", { backupPaths: [], warnings: [] })).toBeNull();
  });
});

describe("outcomeNotice", () => {
  it("says nothing after a clean action", () => {
    expect(outcomeNotice("Backed up to", { backupPaths: [], warnings: [] })).toBeNull();
  });

  it("shows skipped apps as an amber note, with the backup folder to open", () => {
    expect(outcomeNotice("Backed up to", { backupPaths: ["C:\\backup"], warnings: ["Skipped Claude Desktop: its settings file could not be read."] })).toEqual({
      text: "Skipped Claude Desktop: its settings file could not be read. Backed up to C:\\backup.",
      folder: "C:\\backup",
      caution: true
    });
  });
});

describe("agent detection", () => {
  const [profile] = state.agentProfiles;
  if (profile === undefined) {
    throw new Error("The fixture needs an agent profile.");
  }
  const unsure = { ...profile, detected: false, enabled: true, detectionMessage: "Timed out reading the registry." };

  it("treats an inconclusive check as unknown, not absent", () => {
    expect(detectionUnsure(unsure)).toBe(true);
    expect(hasDetectedAgent([unsure])).toBe(true);
  });

  it("treats a disabled or silent miss as not installed", () => {
    expect(detectionUnsure({ ...unsure, enabled: false })).toBe(false);
    expect(detectionUnsure({ ...unsure, detectionMessage: null })).toBe(false);
    expect(hasDetectedAgent([{ ...unsure, detectionMessage: null }])).toBe(false);
  });
});

describe("prompts", () => {
  const prompt = (): string => String(vi.mocked(confirm).mock.lastCall?.[0]);

  it("asks before a link installs anything, naming the publisher", async () => {
    await expect(reviewLinkInstall("Warehouse", "Data Team")).resolves.toBe(true);
    expect(prompt()).toBe("A link asked to install Warehouse from Data Team. Install it?");
  });

  it("says a reset uninstalls everything", async () => {
    await reviewReset();
    expect(prompt()).toContain("Uninstall every package");
  });
});
