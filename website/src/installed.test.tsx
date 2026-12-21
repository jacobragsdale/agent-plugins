import { act, cleanup, render, screen, within } from "@basis/ui/testing";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { afterEach, describe, expect, it, vi } from "vite-plus/test";
import type { AnchorHTMLAttributes } from "react";

import { keys } from "#api/client.ts";
import type { ConnectedDevice, Me } from "#api/client.ts";
import { DeviceReviewProvider } from "#components/device-review.tsx";
import { InstalledPage } from "#pages/installed.tsx";

vi.mock("@tanstack/react-router", () => ({
  Link: ({ children, ...rest }: AnchorHTMLAttributes<HTMLAnchorElement> & { to?: string }) => (
    <a href={rest.to ?? "/"} {...rest}>
      {children}
    </a>
  ),
}));

function renderInstalled(device: ConnectedDevice, ...others: readonly ConnectedDevice[]) {
  const me: Me = {
    account: "CONTOSO\\alice",
    namespace: "alice",
    displayName: "Alice",
    namespaces: ["alice"],
    admin: false,
    groups: [],
    teams: [],
    devices: [device, ...others],
  };
  const queryClient = new QueryClient({
    defaultOptions: {
      queries: {
        retry: false,
        staleTime: Infinity,
      },
    },
  });
  queryClient.setQueryData(keys.me, me);
  queryClient.setQueryData(keys.catalog, { packages: [], bundles: [], teams: [] });
  queryClient.setQueryData(keys.preferences, { exclusions: [] });
  queryClient.setQueryData(keys.downloads, {
    release: { version: "3.10.0", platforms: [{ id: "windows", file: "windows-x64/new.exe" }] },
  });
  queryClient.setQueryData(["download-available", "/downloads/windows-x64/new.exe"], true);
  queryClient.setQueryData(
    ["download-available", "/downloads/windows-x64/agent-plugins.exe"],
    true,
  );
  return render(
    <QueryClientProvider client={queryClient}>
      <DeviceReviewProvider path="/installed">
        <InstalledPage />
      </DeviceReviewProvider>
    </QueryClientProvider>,
  );
}

describe("InstalledPage zero-plugin uninstall", () => {
  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
  });

  it("shows Uninstall Agent Plugins for a helper with no plugins and no setup report yet", () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(() => new Promise<Response>(() => {})),
    );
    renderInstalled({
      device: "CONTOSO-PC:windows",
      os: "windows/10.0.26300.10251",
      version: "3.0.0",
      agents: ["cursor"],
      installed: [],
      setup: null,
      lastSeenAt: new Date().toISOString(),
    });

    expect(screen.getByRole("link", { name: "Download Agent Plugins" })).toBeTruthy();

    act(() => screen.getByRole("button", { name: /Manage/i }).click());
    const uninstallBtn = screen.getByRole("button", { name: "Uninstall Agent Plugins" });
    act(() => uninstallBtn.click());

    const dialog = screen.getByRole("dialog");
    expect(dialog.textContent).toContain("Removes");
    expect(dialog.textContent).toContain("Stays untouched");
    expect(dialog.textContent).not.toContain("0 managed plugins");
    act(() => within(dialog).getByRole("button", { name: "Cancel" }).click());
  });

  it("offers the desktop app and older helpers the update instead of controls they cannot answer", () => {
    renderInstalled({
      device: "CONTOSO-PC:windows",
      os: "windows/10.0.26300.10251",
      version: "2.0.0",
      agents: ["cursor"],
      installed: [],
      setup: null,
      lastSeenAt: new Date().toISOString(),
    });

    expect(screen.getByRole("heading", { name: "Update Agent Plugins" })).toBeTruthy();
    expect(screen.getByRole("link", { name: "Download update" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Uninstall Agent Plugins" })).toBeNull();
  });

  it("shows agent chat hints and doctor troubleshooting guidance on My setup", () => {
    renderInstalled({
      device: "CONTOSO-PC:windows",
      os: "windows/10.0.26300.10251",
      version: "3.0.0",
      agents: ["cursor"],
      installed: [],
      setup: { detected: ["cursor"], repair: [], packages: {} },
      lastSeenAt: new Date(Date.now() - 60 * 60_000).toISOString(),
    });

    expect(
      screen.getByText(/ask Cursor in chat to find plugins, check what’s installed/i),
    ).toBeTruthy();
    expect(screen.getByText(/Or ask Cursor in chat to find plugins/i)).toBeTruthy();
    expect(screen.getByText(/Sync overdue/i)).toBeTruthy();
    expect(screen.getAllByText(/agent-plugins doctor/i).length).toBeGreaterThanOrEqual(1);

    act(() => screen.getByRole("button", { name: /Manage/i }).click());
    expect(screen.getAllByText(/agent-plugins doctor/i).length).toBeGreaterThanOrEqual(2);
  });

  it("shows a clean fallback heading when a device only reports a retired agent", () => {
    renderInstalled({
      device: "CONTOSO-PC:windows",
      os: "windows/10.0.26300.10251",
      version: "3.0.0",
      agents: ["claude-desktop"],
      installed: [],
      setup: null,
      lastSeenAt: new Date().toISOString(),
    });

    expect(screen.getByRole("heading", { name: "No AI agents connected" })).toBeTruthy();
    expect(screen.queryByText(/Connected to/i)).toBeNull();
  });

  it("shows each computer's version and flags the ones that are behind", () => {
    const device = (name: string, version: string): ConnectedDevice => ({
      device: `${name}:windows`,
      os: "windows/10.0.26300.10251",
      version,
      agents: ["cursor"],
      installed: [],
      setup: { detected: ["cursor"], repair: [], packages: {} },
      lastSeenAt: new Date().toISOString(),
    });
    renderInstalled(device("OLD-PC", "3.9.0"), device("NEW-PC", "3.10.0"));

    const names = screen.getAllByRole("option").map((option) => option.textContent);
    expect(names).toEqual([
      expect.stringMatching(/^OLD-PC .* v3\.9\.0 \(update available\)$/),
      expect.stringMatching(/^NEW-PC .* v3\.10\.0$/),
    ]);
    act(() => screen.getByRole("button", { name: /Update available.*Manage/i }).click());
    expect(screen.getByRole("link", { name: "Download it" }).getAttribute("href")).toBe(
      "/downloads/windows-x64/new.exe",
    );
  });
});
