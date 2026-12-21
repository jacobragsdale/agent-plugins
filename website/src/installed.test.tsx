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

function renderInstalled(device: ConnectedDevice) {
  const me: Me = {
    account: "CONTOSO\\alice",
    namespace: "alice",
    displayName: "Alice",
    namespaces: ["alice"],
    admin: false,
    groups: [],
    teams: [],
    app: device,
    devices: [device],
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
  queryClient.setQueryData(keys.downloads, { release: null });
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

  it("shows Uninstall Agent Plugins for a v2.3.6 helper with no plugins and no setup report yet", () => {
    vi.stubGlobal(
      "fetch",
      vi.fn(() => new Promise<Response>(() => {})),
    );
    renderInstalled({
      device: "CONTOSO-PC:windows",
      os: "windows/10.0.26300.10251",
      version: "2.3.6",
      agents: ["cursor"],
      installed: [],
      setup: null,
      lastSeenAt: new Date().toISOString(),
    });

    expect(screen.queryByText(/Update Agent Plugins to change agents/i)).toBeNull();
    expect(screen.getByRole("button", { name: "Scan again" })).toBeTruthy();

    act(() => screen.getByRole("button", { name: /Manage/i }).click());
    const uninstallBtn = screen.getByRole("button", { name: "Uninstall Agent Plugins" });
    act(() => uninstallBtn.click());

    const dialog = screen.getByRole("dialog");
    expect(dialog.textContent).toContain("Removes");
    expect(dialog.textContent).toContain("Stays untouched");
    expect(dialog.textContent).not.toContain("0 managed plugins");
    act(() => within(dialog).getByRole("button", { name: "Cancel" }).click());
  });

  it("still prompts legacy helpers (< 2.2) to update instead of showing Uninstall Agent Plugins", () => {
    renderInstalled({
      device: "CONTOSO-PC:windows",
      os: "windows/10.0.26300.10251",
      version: "2.1.0",
      agents: ["cursor"],
      installed: [],
      setup: null,
      lastSeenAt: new Date().toISOString(),
    });

    expect(screen.getByText(/Update Agent Plugins to change agents/i)).toBeTruthy();
    act(() => screen.getByRole("button", { name: /Manage/i }).click());
    expect(screen.queryByRole("button", { name: "Uninstall Agent Plugins" })).toBeNull();
  });

  it("shows agent chat hints and doctor troubleshooting guidance on My setup", () => {
    renderInstalled({
      device: "CONTOSO-PC:windows",
      os: "windows/10.0.26300.10251",
      version: "2.3.6",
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
      version: "2.3.6",
      agents: ["claude-desktop"],
      installed: [],
      setup: null,
      lastSeenAt: new Date().toISOString(),
    });

    expect(screen.getByRole("heading", { name: "No AI agents connected" })).toBeTruthy();
    expect(screen.queryByText(/Connected to/i)).toBeNull();
  });
});
