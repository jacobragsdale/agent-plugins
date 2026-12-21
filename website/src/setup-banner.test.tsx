import { themeChangeEvent, toast } from "@basis/ui";
import { act, cleanup, render, screen, within } from "@basis/ui/testing";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, beforeEach, describe, expect, it, vi } from "vite-plus/test";
import type { AnchorHTMLAttributes, ReactNode } from "react";

vi.mock("@tanstack/react-router", () => ({
  Link: ({ children, ...rest }: AnchorHTMLAttributes<HTMLAnchorElement> & { to?: string }) => (
    <a href={rest.to ?? "/"} {...rest}>
      {children}
    </a>
  ),
}));

import { keys } from "#api/client.ts";
import type { Me } from "#api/client.ts";
import { DeviceReviewProvider, useReview } from "#components/device-review.tsx";
import { DiscoverySearch } from "#components/discovery-search.tsx";
import { QualityTierBadge } from "#components/package-card.tsx";
import {
  InstallAction,
  SetupBanner,
  SetupDialog,
  SetupGuide,
  UninstallAction,
  getTrackedActionsSnapshot,
  readPendingTarget,
  reconcileTrackedActions,
  resetActionTrackerForTests,
  startTrackedAction,
} from "#components/setup-banner.tsx";
import { openPalette } from "#shell.tsx";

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

function renderWithMe(me: Me, ui: ReactNode, available = true) {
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
    available,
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
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  it("opens the full skill review synchronously and allows cancellation of an early click", async () => {
    const device = { device: "PC:windows", version: "2.3.5", agents: ["cursor"], installed: [] };
    const request = vi.fn(() => new Promise<Response>(() => {}));
    vi.stubGlobal("fetch", request);
    const { queryClient } = renderWithMe(
      { ...makeMe([]), app: device, devices: [device] },
      <DeviceReviewProvider path="/">
        <InstallAction id="official/sql-migration-review" name="SQL Migration Review" />
      </DeviceReviewProvider>,
    );
    queryClient.setQueryData(keys.catalog, {
      packages: [{ id: "official/sql-migration-review", components: [{ kind: "skill" }] }],
    });
    act(() => screen.getByRole("button", { name: "Install SQL Migration Review" }).click());
    const dialog = screen.getByRole("dialog");
    expect(dialog.textContent).toContain("Install SQL Migration Review?");
    expect(dialog.textContent).toContain("shared folder");
    expect(dialog.textContent).not.toMatch(/Connecting|Checking|Preparing/);
    const install = within(dialog).getByRole("button", { name: "Install for Cursor" });
    act(() => install.click());
    expect(install.getAttribute("aria-busy")).toBe("true");
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2500);
    });
    expect(request).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("dialog")).toBe(dialog);
    act(() => within(dialog).getByRole("button", { name: "Cancel" }).click());
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("shows a cached endpoint on the first render and reserves unverified fields", () => {
    const device = { device: "PC:windows", version: "2.3.5", agents: ["cursor"], installed: [] };
    vi.stubGlobal(
      "fetch",
      vi.fn(() => new Promise<Response>(() => {})),
    );
    const { queryClient } = renderWithMe(
      { ...makeMe([]), app: device, devices: [device] },
      <DeviceReviewProvider path="/">
        <InstallAction id="official/jira-remote" name="Jira" />
      </DeviceReviewProvider>,
    );
    queryClient.setQueryData(keys.pkg("official", "jira-remote"), {
      namespace: "official",
      id: "official/jira-remote",
      components: [],
      mcpServers: [
        {
          name: "jira",
          transport: "streamable-http",
          url: "https://jira-mcp.contoso.internal/mcp",
          headers: { Authorization: "Bearer ${TOKEN}" },
          env: [{ name: "TOKEN", required: true }],
        },
      ],
    });
    act(() => screen.getByRole("button", { name: "Install Jira" }).click());
    const dialog = screen.getByRole("dialog");
    expect(dialog.textContent).toContain(
      "official-jira connects to https://jira-mcp.contoso.internal/mcp and sends Authorization: Bearer ${TOKEN}",
    );
    expect(dialog.querySelector("form > div[aria-busy=true]")).toBeTruthy();
    expect(dialog.querySelector("input")).toBeNull();
    act(() => within(dialog).getByRole("button", { name: "Cancel" }).click());
  });

  it("shows the bundle contents and uninstall review while the connection is pending", () => {
    const device = {
      device: "PC:windows",
      version: "2.3.5",
      agents: ["cursor"],
      installed: ["team/old"],
    };
    vi.stubGlobal(
      "fetch",
      vi.fn(() => new Promise<Response>(() => {})),
    );
    const { queryClient } = renderWithMe(
      { ...makeMe([]), app: device, devices: [device] },
      <DeviceReviewProvider path="/">
        <InstallAction
          kind="bundle"
          id="team/starter"
          name="Starter"
          memberIds={["team/a", "team/b"]}
          memberNames={{ "team/a": "First", "team/b": "Second" }}
        />
        <UninstallAction id="team/old" name="Old plugin" />
      </DeviceReviewProvider>,
    );
    queryClient.setQueryData(keys.bundle("team", "starter"), {
      packages: [
        {
          id: "team/a",
          namespace: "team",
          components: [],
          mcpServers: [
            {
              name: "issues",
              url: "https://example.test/mcp",
              transport: "streamable-http",
              env: [],
            },
          ],
        },
        { id: "team/b", namespace: "team", components: [{ kind: "skill" }] },
      ],
    });
    act(() => screen.getByRole("button", { name: "Install Starter" }).click());
    expect(screen.getByRole("dialog").textContent).toContain(
      "team-issues connects to https://example.test/mcp",
    );
    expect(screen.getByRole("dialog").textContent).toContain("Includes 2 plugins: First, Second");
    act(() => screen.getByRole("button", { name: "Cancel" }).click());
    act(() => screen.getByRole("button", { name: "Uninstall Old plugin" }).click());
    expect(screen.getByRole("dialog").textContent).toContain("Uninstall Old plugin?");
  });

  it("offers the installer while its availability check is in flight", () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(() => new Promise<Response>(() => {})),
    );
    const qc = new QueryClient();
    render(
      <QueryClientProvider client={qc}>
        <SetupGuide />
      </QueryClientProvider>,
    );
    expect(screen.getByRole("link", { name: "Download Agent Plugins" }).getAttribute("href")).toBe(
      "/downloads/windows-x64/agent-plugins.exe",
    );
  });

  it("shows a failed launch directly and lets the user retry", async () => {
    const device = { device: "PC:windows", version: "2.3.5", agents: ["cursor"], installed: [] };
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json({ error: "unavailable" }, { status: 503 })),
    );
    renderWithMe(
      { ...makeMe([]), app: device, devices: [device] },
      <DeviceReviewProvider path="/">
        <InstallAction id="official/sql-migration-review" name="SQL Migration Review" />
      </DeviceReviewProvider>,
    );
    await act(async () => {
      screen.getByRole("button", { name: "Install SQL Migration Review" }).click();
      await vi.advanceTimersByTimeAsync(50);
    });
    expect(screen.getByRole("dialog").textContent).toContain("Review interrupted");
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
  });

  it("uses one download name as the portal theme changes", () => {
    renderWithMe({ ...makeMe([]), app: null, devices: [] }, <SetupGuide />);
    const link = screen.getByRole("link", { name: "Download Agent Plugins" });
    try {
      for (const mode of ["dark", "light", "system"]) {
        document.cookie = "basis-ui-preferences=" + mode + ".compact.full.ink.host; path=/";
        act(() => {
          document.dispatchEvent(new Event(themeChangeEvent));
        });
        expect(link.getAttribute("download")).toBe("Agent-Plugins-Setup.exe");
        const url = new URL(link.getAttribute("href") ?? "", "https://example.test");
        expect(url.searchParams.get("theme")).toBe(mode === "system" ? null : mode);
      }
    } finally {
      document.cookie = "basis-ui-preferences=; Max-Age=0; path=/";
    }
  });

  it("offers one installer, explains the next step and keeps waiting for a report", async () => {
    const fresh = { ...makeMe([]), app: null, devices: [] };
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json(fresh)),
    );
    renderWithMe(fresh, <SetupBanner />);
    await act(async () => {
      screen.getByRole("button", { name: "Connect my AI agents" }).click();
      await vi.advanceTimersByTimeAsync(50);
    });
    const dialog = screen.getByRole("dialog");
    expect(dialog.textContent).not.toMatch(
      /Windows|Linux|Already set up|Open setup|Check connection/i,
    );
    expect(screen.getByText(/Open the installer and connect your AI agent/)).toBeTruthy();
    const download = screen.getByRole("link", { name: "Download Agent Plugins" });
    expect(download.getAttribute("href")).toBe("/downloads/windows-x64/agent-plugins.exe");
    expect(download.getAttribute("download")).toBe("Agent-Plugins-Setup.exe");
    download.addEventListener("click", (event) => event.preventDefault());
    act(() => download.click());
    expect(screen.getByText(/Waiting for Agent Plugins to connect/)).toBeTruthy();
    expect(screen.getByText("Agent-Plugins-Setup.exe")).toBeTruthy();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(46000);
    });
    expect(screen.getByText(/Still waiting/)).toBeTruthy();
    expect(screen.getByRole("link", { name: "Download again" })).toBeTruthy();
  });

  it("skips first setup when the helper has already reported", () => {
    renderWithMe(makeMe([]), <SetupBanner />);
    expect(screen.queryByRole("button", { name: "Connect my AI agents" })).toBeNull();
  });

  it("offers a retry instead of a broken installer", () => {
    renderWithMe({ ...makeMe([]), app: null, devices: [] }, <SetupGuide />, false);
    expect(screen.getByRole("alert").textContent).toMatch(/unavailable/);
    expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
    expect(screen.queryByRole("link")).toBeNull();
  });

  it("keeps the review step open when a fresh setup connects", async () => {
    let report: Me = { ...makeMe([]), app: null, devices: [] };
    vi.stubGlobal(
      "fetch",
      vi.fn(async () => Response.json(report)),
    );
    renderWithMe(
      report,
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
    expect(screen.getByRole("link", { name: "Download Agent Plugins" })).toBeTruthy();
    report = makeMe([]);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(2100);
    });
    // Chromium may deliver the query notification after the poll timer fires.
    await vi.waitFor(() => {
      expect(screen.getByRole("dialog").textContent).toContain("Cursor is connected");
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
        description: "Ready in Cursor.",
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
    expect(screen.getByText("All 2 installed")).toBeTruthy();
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
    expect(screen.getByText("Install 1 remaining")).toBeTruthy();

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
    expect(screen.queryByRole("link", { name: "Open setup" })).toBeNull();
    expect(screen.getByRole("button", { name: "Refresh status" })).toBeTruthy();
    expect(screen.getByRole("link", { name: /Try again/ })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Dismiss" })).toBeTruthy();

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

  it("can stop waiting after cancelling in the helper without claiming success", () => {
    const add = vi.spyOn(toast, "add").mockReturnValue("toast");
    renderWithMe(makeMe([]), <InstallAction id="official/a" name="Example" />);
    act(() => {
      screen
        .getByRole("link", { name: "Install Example" })
        .dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true }));
    });
    act(() => screen.getByRole("button", { name: "Stop waiting" }).click());
    expect(getTrackedActionsSnapshot().size).toBe(0);
    act(() => {
      vi.advanceTimersByTime(19000);
    });
    expect(add).toHaveBeenLastCalledWith(expect.objectContaining({ title: "Stopped checking" }));
    expect(screen.queryByRole("alert")).toBeNull();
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

  it("appends theme with & when manifest download URL already has query params", () => {
    document.cookie = "basis-ui-preferences=dark.compact.full.ink.host; path=/";
    try {
      const queryClient = new QueryClient({
        defaultOptions: { queries: { retry: false, staleTime: Infinity } },
      });
      queryClient.setQueryData(keys.downloads, {
        schemaVersion: 1,
        release: {
          version: "2.3.6",
          platforms: [{ id: "windows", file: "windows-x64/agent-plugins.exe?v=2" }],
        },
      });
      queryClient.setQueryData(
        ["download-available", "/downloads/windows-x64/agent-plugins.exe?v=2"],
        true,
      );
      render(
        <QueryClientProvider client={queryClient}>
          <SetupGuide />
        </QueryClientProvider>,
      );
      const link = screen.getByRole("link", { name: "Download Agent Plugins" });
      expect(link.getAttribute("href")).toBe(
        "/downloads/windows-x64/agent-plugins.exe?v=2&theme=dark",
      );
    } finally {
      document.cookie = "basis-ui-preferences=; Max-Age=0; path=/";
    }
  });

  it("clears ap.pendingTarget when SetupDialog unmounts via SPA navigation", () => {
    const { unmount } = renderWithMe(
      { ...makeMe([]), app: null, devices: [] },
      <SetupDialog
        initiallyOpen
        id="official/sql"
        name="SQL"
        trigger={<button type="button">Install</button>}
      />,
    );
    expect(readPendingTarget()?.id).toBe("official/sql");
    unmount();
    expect(readPendingTarget()).toBeNull();
  });

  it("renders a structured Removes / Stays untouched layout for Uninstall Agent Plugins", () => {
    const device = {
      device: "CONTOSO-PC:windows",
      version: "2.3.6",
      agents: ["cursor"],
      installed: ["official/sql-migration-review"],
    };
    vi.stubGlobal(
      "fetch",
      vi.fn(() => new Promise<Response>(() => {})),
    );
    function Trigger() {
      const review = useReview(device);
      return (
        <button
          type="button"
          onClick={() =>
            review?.({
              action: "remove",
              kind: "setup",
              id: "agent-plugins",
              name: "Agent Plugins",
            })
          }
        >
          Uninstall Agent Plugins
        </button>
      );
    }
    renderWithMe(
      { ...makeMe(["official/sql-migration-review"]), app: device, devices: [device] },
      <DeviceReviewProvider path="/installed">
        <Trigger />
      </DeviceReviewProvider>,
    );
    act(() => screen.getByRole("button", { name: "Uninstall Agent Plugins" }).click());
    const dialog = screen.getByRole("dialog");
    expect(dialog.textContent).toContain("Removes");
    expect(dialog.textContent).toContain("1 managed plugin");
    expect(dialog.textContent).toContain("Stays untouched");
    expect(dialog.textContent).toContain("You can reinstall anytime.");
    expect(dialog.textContent).not.toContain("Close Cursor");
    act(() => within(dialog).getByRole("button", { name: "Cancel" }).click());
  });

  it("dispatches Cmd+K on Apple platforms and Ctrl+K elsewhere for Quick search", () => {
    const received: KeyboardEvent[] = [];
    const listener = (e: KeyboardEvent) => received.push(e);
    document.addEventListener("keydown", listener);
    const originalUA = navigator.userAgent;
    try {
      Object.defineProperty(navigator, "userAgent", {
        configurable: true,
        value: "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_0)",
      });
      openPalette();
      expect(received.at(-1)?.metaKey).toBe(true);
      expect(received.at(-1)?.ctrlKey).toBe(false);

      Object.defineProperty(navigator, "userAgent", {
        configurable: true,
        value: "Mozilla/5.0 (Windows NT 10.0; Win64; x64)",
      });
      openPalette();
      expect(received.at(-1)?.ctrlKey).toBe(true);
      expect(received.at(-1)?.metaKey).toBe(false);
    } finally {
      Object.defineProperty(navigator, "userAgent", {
        configurable: true,
        value: originalUA,
      });
      document.removeEventListener("keydown", listener);
    }
  });

  it("keeps the Discover tagline generic and names connected agents in setup guidance", () => {
    render(<DiscoverySearch kind="all" agents="Cursor" query="" onChange={vi.fn()} />);
    expect(screen.getByText("Give your AI agents new skills and tools.")).toBeDefined();
    act(() => screen.getByRole("button", { name: "How it works" }).click());
    const howDialog = screen.getByRole("dialog");
    expect(howDialog.textContent).toContain("Ask your agent");
    expect(howDialog.textContent).toContain("ask Cursor to find plugins");
    expect(howDialog.textContent).toContain("link you right back here to install in one click");
    cleanup();

    renderWithMe(
      makeMe([]),
      <SetupDialog initiallyOpen trigger={<button type="button">Connect</button>} />,
    );
    const postConnect = screen.getByRole("dialog");
    expect(postConnect.textContent).toContain("ask Cursor in chat to find plugins or troubleshoot");
  });
});
