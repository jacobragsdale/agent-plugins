import { toast } from "@basis/ui";
import { act, cleanup, render, screen } from "@basis/ui/testing";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import type { ReactNode } from "react";

import { keys } from "#api/client.ts";
import type { Me } from "#api/client.ts";
import { QualityTierBadge } from "#components/package-card.tsx";
import {
  InstallAction,
  UninstallAction,
  getTrackedActionsSnapshot,
  reconcileTrackedActions,
  resetActionTrackerForTests,
  startTrackedAction,
} from "#components/setup-banner.tsx";

function makeMe(installed: readonly string[]): Me {
  return {
    account: "CONTOSO\\alice",
    namespace: "alice",
    displayName: "Alice",
    namespaces: ["alice"],
    admin: false,
    groups: [],
    teams: [],
    app: {
      os: "Windows 11",
      version: "2.1.0",
      environment: "windows-vdi",
      agents: ["cursor"],
      installed,
    },
    devices: [
      {
        device: "CONTOSO-PC:windows",
        os: "Windows 11",
        version: "2.1.0",
        environment: "windows-vdi",
        agents: ["cursor"],
        installed,
      },
    ],
  };
}

function renderWithMe(me: Me, ui: ReactNode) {
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: {
        retry: false,
        staleTime: Infinity,
      },
    },
  });
  queryClient.setQueryData(keys.me, me);
  queryClient.setQueryData(keys.downloads, { release: null });
  queryClient.setQueryData(
    ["download-available", "/downloads/windows-x64/agent-plugins.exe"],
    true,
  );
  queryClient.setQueryData(
    ["download-available", "/downloads/linux-x64/agent-plugins.tar.gz"],
    true,
  );
  return {
    queryClient,
    ...render(<QueryClientProvider client={queryClient}>{ui}</QueryClientProvider>),
  };
}

describe("external action tracker & bundle installs", () => {
  beforeEach(() => {
    resetActionTrackerForTests();
    vi.useFakeTimers();
  });

  afterEach(() => {
    cleanup();
    resetActionTrackerForTests();
    vi.restoreAllMocks();
    vi.useRealTimers();
  });

  it("keeps the review step open when a fresh setup connects", async () => {
    const { queryClient } = renderWithMe(
      { ...makeMe([]), app: null, devices: [] },
      <InstallAction
        id="official/onboarding"
        name="Starter kit"
        kind="bundle"
        memberIds={["official/a"]}
      />,
    );
    await act(async () => {
      screen.getByRole("button", { name: "Install Starter kit" }).click();
      await vi.advanceTimersByTimeAsync(30);
    });
    expect(screen.getByRole("link", { name: "Open setup" }).getAttribute("href")).toBe(
      "agent-plugins://setup?install=official%2Fonboarding&kind=bundle",
    );
    await act(async () => {
      queryClient.setQueryData(keys.me, makeMe([]));
      await vi.advanceTimersByTimeAsync(30);
    });
    expect(
      screen.getByRole("link", { name: "Review & install Starter kit" }).getAttribute("href"),
    ).toBe("agent-plugins://install/official/onboarding");
  });

  it("never confirms a missing device's install or removal from another device", () => {
    vi.spyOn(toast, "add").mockReturnValue("toast");
    for (const action of ["install", "uninstall"] as const) {
      startTrackedAction({
        action,
        targetId: "official/a",
        targetKind: "package",
        name: "Review",
        device: "OTHER:windows",
        trackedIds: ["official/a"],
      });
    }
    reconcileTrackedActions(makeMe(["official/a"]));
    reconcileTrackedActions(makeMe([]));
    expect(getTrackedActionsSnapshot().size).toBe(2);
  });

  it("fires success toast and dismisses opening toast even after InstallAction unmounts", () => {
    const addSpy = vi.spyOn(toast, "add").mockReturnValue("toast-open-1");
    const closeSpy = vi.spyOn(toast, "close").mockImplementation(() => {});

    const { unmount } = renderWithMe(
      makeMe([]),
      <InstallAction id="data-team/overnight-triage" name="Overnight Batch Triage" />,
    );

    const link = screen.getByRole("link", { name: "Install Overnight Batch Triage" });
    expect(link.getAttribute("href")).toBe("agent-plugins://install/data-team/overnight-triage");

    act(() => {
      link.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    });

    expect(addSpy).toHaveBeenCalledWith(
      expect.objectContaining({
        title: "Opening Agent Plugins for Overnight Batch Triage",
      }),
    );
    expect(screen.getByText("Waiting…")).toBeTruthy();

    // Unmount the button before confirmation arrives (simulating conditional swap to Installed).
    unmount();

    // Reconcile /api/v2/me update via the module-level store (as ActionTrackerObserver does in Shell).
    act(() => {
      reconcileTrackedActions(makeMe(["data-team/overnight-triage"]));
    });

    expect(closeSpy).toHaveBeenCalledWith("toast-open-1");
    expect(addSpy).toHaveBeenCalledWith(
      expect.objectContaining({
        title: "Installed Overnight Batch Triage",
        type: "success",
      }),
    );
    expect(getTrackedActionsSnapshot().size).toBe(0);
  });

  it("tracks visible bundle members (including partial-access 2-of-3 bundles) instead of bundle ID", () => {
    const addSpy = vi.spyOn(toast, "add").mockReturnValue("toast-bundle-1");
    const closeSpy = vi.spyOn(toast, "close").mockImplementation(() => {});

    // Carol sees 2 of 3 members in data-team/starter-kit; 1 member is hidden.
    const visibleMembers = ["data-team/overnight-triage", "data-team/sql-checks"];
    renderWithMe(
      makeMe([]),
      <InstallAction
        id="data-team/starter-kit"
        name="Data Team Starter Kit"
        label="Install bundle"
        kind="bundle"
        memberIds={visibleMembers}
        memberNames={{
          "data-team/overnight-triage": "Overnight Batch Triage",
          "data-team/sql-checks": "SQL Checks",
        }}
      />,
    );

    const link = screen.getByRole("link", { name: "Install Data Team Starter Kit" });
    act(() => {
      link.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    });

    expect(screen.getByText("Installing… 0 of 2 confirmed")).toBeTruthy();

    // Even though bundle ID "data-team/starter-kit" never appears in /me,
    // installing both visible members completes cleanly without timeout warning!
    act(() => {
      reconcileTrackedActions(makeMe(["data-team/overnight-triage"]));
    });
    expect(getTrackedActionsSnapshot().size).toBe(1);

    act(() => {
      reconcileTrackedActions(makeMe(["data-team/overnight-triage", "data-team/sql-checks"]));
    });
    expect(closeSpy).toHaveBeenCalledWith("toast-bundle-1");
    expect(addSpy).toHaveBeenCalledWith(
      expect.objectContaining({
        title: "Installed Data Team Starter Kit",
        type: "success",
      }),
    );
    expect(getTrackedActionsSnapshot().size).toBe(0);
  });

  it("shows Installed for complete bundles, Install remaining for partial, and disabled for empty", () => {
    renderWithMe(
      makeMe(["official/a", "official/b"]),
      <InstallAction
        id="official/onboarding"
        name="Company Essentials Starter Kit"
        label="Install bundle"
        kind="bundle"
        memberIds={["official/a", "official/b"]}
      />,
    );
    expect(screen.getByText("Installed")).toBeTruthy();
    expect(screen.queryByRole("link", { name: /Install/ })).toBeNull();

    cleanup();
    renderWithMe(
      makeMe(["official/a"]),
      <InstallAction
        id="official/onboarding"
        name="Company Essentials Starter Kit"
        label="Install bundle"
        kind="bundle"
        memberIds={["official/a", "official/b"]}
      />,
    );
    expect(screen.getByText("Install remaining (1)")).toBeTruthy();

    cleanup();
    renderWithMe(
      makeMe(["official/a"]),
      <InstallAction
        id="empty/kit"
        name="Empty Kit"
        label="Install bundle"
        kind="bundle"
        memberIds={[]}
      />,
    );
    const disabledBtn = screen.getByRole("button", { name: "No accessible plugins" });
    expect(disabledBtn.hasAttribute("disabled")).toBe(true);
  });

  it("shows inline recovery controls on timeout and resolves on late approval", () => {
    const addSpy = vi.spyOn(toast, "add").mockReturnValue("toast-slow");
    const closeSpy = vi.spyOn(toast, "close").mockImplementation(() => {});

    renderWithMe(
      makeMe([]),
      <InstallAction
        id="official/onboarding"
        name="Company Essentials Starter Kit"
        kind="bundle"
        memberIds={["official/a", "official/b"]}
        memberNames={{ "official/a": "SQL Review", "official/b": "Executive Brief" }}
      />,
    );

    const link = screen.getByRole("link", { name: "Install Company Essentials Starter Kit" });
    act(() => {
      link.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    });

    // Second click while waiting is suppressed (no duplicate attempt/toast).
    const callsAfterFirst = addSpy.mock.calls.length;
    act(() => {
      link.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    });
    expect(addSpy.mock.calls.length).toBe(callsAfterFirst);

    // Advance past timeout -> warning + inline recovery naming missing members.
    act(() => {
      vi.advanceTimersByTime(19000);
    });
    expect(closeSpy).toHaveBeenCalledWith("toast-slow");
    expect(screen.getByRole("alert")).toBeTruthy();
    expect(screen.getByText(/SQL Review, Executive Brief/)).toBeTruthy();
    const openSetup = screen.getByRole("link", { name: "Open setup" });
    expect(openSetup.getAttribute("href")).toBe(
      "agent-plugins://setup?install=official%2Fonboarding&kind=bundle",
    );
    expect(screen.getByRole("button", { name: "Refresh status" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();

    // Late approval reconciles cleanly and fires success toast.
    act(() => {
      reconcileTrackedActions(makeMe(["official/a", "official/b"]));
    });
    expect(addSpy).toHaveBeenCalledWith(
      expect.objectContaining({
        title: "Installed Company Essentials Starter Kit",
        type: "success",
      }),
    );
    expect(getTrackedActionsSnapshot().size).toBe(0);
  });

  it("tracks uninstall waiting state and fires Uninstalled toast after unmount", () => {
    const addSpy = vi.spyOn(toast, "add").mockReturnValue("toast-rm-1");
    const closeSpy = vi.spyOn(toast, "close").mockImplementation(() => {});

    const { unmount } = renderWithMe(
      makeMe(["data-team/overnight-triage"]),
      <UninstallAction
        id="data-team/overnight-triage"
        name="Overnight Batch Triage"
        device="CONTOSO-PC:windows"
      />,
    );

    const link = screen.getByRole("link", { name: "Uninstall Overnight Batch Triage" });
    act(() => {
      link.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    });

    expect(screen.getByText("Removing…")).toBeTruthy();

    // Duplicate start returns false while waiting.
    expect(
      startTrackedAction({
        action: "uninstall",
        targetId: "data-team/overnight-triage",
        targetKind: "package",
        name: "Overnight Batch Triage",
        device: "CONTOSO-PC:windows",
        trackedIds: ["data-team/overnight-triage"],
      }),
    ).toBe(false);

    unmount();

    act(() => {
      reconcileTrackedActions(makeMe([]));
    });

    expect(closeSpy).toHaveBeenCalledWith("toast-rm-1");
    expect(addSpy).toHaveBeenCalledWith(
      expect.objectContaining({
        title: "Uninstalled Overnight Batch Triage",
        type: "success",
      }),
    );
  });

  it("exposes Team-Verified accessible text on verified team badges", () => {
    const { container } = render(<QualityTierBadge tier="team" teamVerified />);
    expect(container.textContent).toContain("Team-Verified");
  });
});
