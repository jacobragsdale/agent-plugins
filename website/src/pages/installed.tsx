import {
  Button,
  cn,
  TextLink,
  ChevronDownIcon,
  CopyButton,
  DateTime,
  NativeSelect,
  NativeSelectOption,
  Skeleton,
  toast,
} from "@basis/ui";
import { Link } from "@tanstack/react-router";
import { useEffect, useState } from "react";
import type { ReactElement } from "react";
import { useCatalog, useMe, usePreferences, useRestorePackage } from "#api/client.ts";
import type { ConnectedDevice, CatalogPackage } from "#api/client.ts";
import {
  connectedAgents,
  formatAgentName,
  pluginAgents,
  agentList,
  detectedAgents as setupApps,
  installedFor,
  sharedSkills,
} from "#agent-choices.ts";
import { hasSkill, isMcpServer } from "#catalog.ts";
import { PluginIcon } from "#components/package-card.tsx";
import { PluginUsage } from "#components/plugin-usage.tsx";
import {
  deviceDisplayLabel,
  needsUpgrade,
  primaryDevice,
  SetupGuide,
  UninstallAction,
} from "#components/setup-banner.tsx";
import { useReview, useSetupProgress } from "#components/device-review.tsx";
import type { SetupAction } from "#components/device-review.tsx";
import { RefreshButton } from "#components/feedback.tsx";

// The helper runs every 15 minutes. Allow for two missed reports and
// five minutes of jitter. This measures sync health, not agent processes.
export function connectionStatus(device: ConnectedDevice | null, now: number) {
  if (!device || (!device.agents?.length && !device.setup)) return "Disconnected";
  const last = Date.parse(device.lastSeenAt ?? "");
  if (!Number.isFinite(last) || last > now + 5 * 60_000) return "Unknown";
  return now - last >= 35 * 60_000 ? "Disconnected" : "Connected";
}

function AppIcon({ id }: { readonly id: string }) {
  const color =
    id === "github-copilot"
      ? "bg-primary/10 text-primary"
      : id.startsWith("claude")
        ? "bg-warning/10 text-warning"
        : "bg-muted text-foreground";
  return (
    <span
      aria-hidden="true"
      className={cn("grid size-9 shrink-0 place-items-center rounded-xl text-sm font-bold", color)}
    >
      {id === "cursor" ? (
        <svg viewBox="0 0 24 24" className="size-6">
          <path fill="currentColor" d="M12 1 2 6.5v11L12 23l10-5.5v-11z" />
          <path className="fill-card" d="m3.4 7.1 8.6-4.7L20.6 7 12 12zm0 0 8.6 5v9.2z" />
        </svg>
      ) : id === "github-copilot" ? (
        <svg
          viewBox="0 0 24 24"
          className="size-6"
          fill="none"
          stroke="currentColor"
          strokeWidth="1.8"
        >
          <rect x="3" y="4" width="8" height="7" rx="3" />
          <rect x="13" y="4" width="8" height="7" rx="3" />
          <path d="M4 10q-2 2-2 6 10 10 20 0 0-4-2-6M9 14v2m6-2v2" />
        </svg>
      ) : id.startsWith("claude") ? (
        <svg viewBox="0 0 24 24" className="size-6" stroke="currentColor" strokeWidth="2.4">
          {Array.from({ length: 12 }, (_, i) => (
            <path key={i} transform={"rotate(" + String(30 * i) + " 12 12)"} d="M12 12 11.5 2" />
          ))}
        </svg>
      ) : id === "opencode" ? (
        "OC"
      ) : (
        formatAgentName(id).slice(0, 2)
      )}
    </span>
  );
}

function syncText(device: ConnectedDevice, now: number) {
  const state = connectionStatus(device, now);
  if (state === "Unknown") return "Sync unknown";
  if (state === "Disconnected") return "Sync delayed";
  const minutes = Math.floor((now - Date.parse(device.lastSeenAt ?? "")) / 60000);
  return minutes < 1 ? "Synced just now" : "Synced " + String(minutes) + " min ago";
}

type Manage = (action: SetupAction, id: string, name: string) => void;
function PluginDetails({
  pkg,
  device,
  manage,
}: {
  readonly pkg: CatalogPackage;
  readonly device: ConnectedDevice;
  readonly manage: Manage | null;
}) {
  const pending = useSetupProgress();
  const connector = isMcpServer(pkg);
  const pkgHasSkill = hasSkill(pkg);
  const info = device.setup?.packages[pkg.id];
  const connected = connectedAgents(device);
  const connectorTargets = connector ? pluginAgents(device, pkg.id, true, false) : [];
  const targets = pluginAgents(device, pkg.id, connector, pkgHasSkill);
  return (
    <div className="space-y-3 text-sm">
      {connector && manage && info && (
        <div className="flex flex-wrap items-center gap-2">
          <span className="text-muted-foreground">Connector access</span>
          {connected.map((id) => {
            const allowed = info.connectors.includes(id);
            return (
              <Button
                key={id}
                disabled={!!pending}
                size="sm"
                variant="outline"
                onClick={() =>
                  manage(
                    allowed ? "revoke" : "allow",
                    pkg.id + "@" + id,
                    pkg.name + " in " + formatAgentName(id),
                  )
                }
              >
                {allowed ? "Remove from " : "Allow in "}
                {formatAgentName(id)}
              </Button>
            );
          })}
        </div>
      )}
      <PluginUsage
        pkg={pkg}
        installed
        targets={targets}
        connected={connected}
        connector={connector}
        connectorActive={connectorTargets.length > 0}
        surface="installed"
      />
    </div>
  );
}

function InstalledPlugins({
  delayed,
  device,
  manage,
}: {
  readonly device: ConnectedDevice;
  readonly manage: Manage | null;
  readonly delayed: boolean;
}) {
  const catalog = useCatalog();
  const [expanded, expand] = useState("");
  const [filter, setFilter] = useState("");
  const agents = connectedAgents(device);
  const byId = new Map(catalog.data?.packages.map((p) => [p.id, p]));
  const all = device.installed ?? [];
  function availableIn(id: string, agent: string) {
    const pkg = byId.get(id);
    return installedFor(
      device.setup?.packages[id]?.apps ?? [],
      pkg ? hasSkill(pkg) : false,
      agent,
    );
  }
  const canFilter =
    agents.length > 1 &&
    all.every((id) => device.setup?.packages[id]) &&
    all.some(
      (id) =>
        agents.some((agent) => availableIn(id, agent)) &&
        !agents.every((agent) => availableIn(id, agent)),
    );
  const active = canFilter && agents.includes(filter) ? filter : "";
  const ids = all.filter((id) => !active || availableIn(id, active));
  return (
    <section className="space-y-3">
      <div className="flex min-h-10 flex-wrap items-center justify-between gap-2">
        <h2 className="text-lg font-semibold">
          Installed plugins{" "}
          <span className="ml-1 text-base font-normal text-muted-foreground">{ids.length}</span>
        </h2>
        {catalog.isLoading && agents.length > 1 ? (
          <Skeleton className="h-9 w-32" />
        ) : (
          canFilter && (
            <NativeSelect
              aria-label="Filter plugins by agent"
              value={active}
              onChange={(e) => setFilter(e.target.value)}
            >
              <NativeSelectOption value="">All agents</NativeSelectOption>
              {agents.map((id) => (
                <NativeSelectOption key={id} value={id}>
                  {formatAgentName(id)}
                </NativeSelectOption>
              ))}
            </NativeSelect>
          )
        )}
      </div>
      <div className="divide-y rounded-xl border border-edge bg-card px-4 sm:px-6">
        {catalog.isError && (
          <div
            role="alert"
            className="flex flex-wrap items-center justify-between gap-3 py-3 text-sm"
          >
            Couldn’t load plugin details.
            <RefreshButton checks={{ catalog: catalog.refetch }} label="Try again" />
          </div>
        )}
        {!ids.length && (
          <div className="flex flex-wrap items-center gap-3 py-5 text-sm">
            {active ? (
              <>
                <span>No plugins in {formatAgentName(active)}.</span>
                <Button variant="outline" onClick={() => setFilter("")}>
                  Show all
                </Button>
              </>
            ) : (
              <div className="space-y-1">
                <div>
                  {agents.length
                    ? "No plugins installed yet for " + agentList(agents) + "."
                    : "Your installed plugins will appear here."}{" "}
                  <TextLink render={<Link to="/" />}>Browse plugins</TextLink>
                </div>
                {agents.length > 0 && (
                  <p className="text-xs text-muted-foreground">
                    Or ask {agentList(agents, "disjunction")} in chat to find plugins or
                    troubleshoot connections.
                  </p>
                )}
              </div>
            )}
          </div>
        )}
        {ids.map((id) => {
          if (catalog.isLoading)
            return (
              <div key={id} className="flex items-center gap-4 py-4">
                <Skeleton className="size-11" />
                <div className="flex-1 space-y-2">
                  <Skeleton className="h-5 w-1/3" />
                  <Skeleton className="h-4 w-2/3" />
                </div>
              </div>
            );
          const pkg = byId.get(id);
          const open = expanded === id;
          const access = agents.filter((agent) => availableIn(id, agent));
          const scope =
            device.setup?.packages[id] && access.length > 0 && access.length < agents.length
              ? access.map(formatAgentName).join(", ")
              : "";
          return (
            <div key={id}>
              <button
                type="button"
                className="group flex w-full cursor-pointer items-center gap-3 rounded-lg py-4 text-left sm:gap-4"
                aria-expanded={open}
                onClick={() => expand(open ? "" : id)}
              >
                {pkg && <PluginIcon pkg={pkg} />}
                <span className="min-w-0 flex-1">
                  <span className="block font-semibold wrap-anywhere group-hover:text-primary">
                    {pkg?.name ?? id}
                  </span>
                  <span className="line-clamp-2 text-sm text-muted-foreground">
                    {pkg?.description}
                  </span>
                  {scope && <span className="text-xs font-medium text-primary">{scope}</span>}
                </span>
                <ChevronDownIcon
                  aria-hidden="true"
                  className={cn("size-5 shrink-0", open && "rotate-180")}
                />
              </button>
              {open && (
                <div className="space-y-3 pb-4 sm:pl-15">
                  {pkg && <PluginDetails pkg={pkg} device={device} manage={manage} />}
                  <div className="flex flex-wrap items-center justify-between gap-3 border-t border-border/50 pt-3">
                    {pkg ? (
                      <TextLink
                        render={
                          <Link
                            to="/p/$ns/$pkg"
                            params={{ ns: pkg.namespace, pkg: pkg.packageId }}
                          />
                        }
                      >
                        View plugin
                      </TextLink>
                    ) : (
                      <span />
                    )}
                    {!delayed ? (
                      <UninstallAction id={id} name={pkg?.name ?? id} device={device.device} />
                    ) : (
                      <p className="text-xs text-muted-foreground">Reconnect to uninstall.</p>
                    )}
                  </div>
                </div>
              )}
            </div>
          );
        })}
      </div>
    </section>
  );
}

function ConnectedSetup({
  device,
  now,
}: {
  readonly device: ConnectedDevice;
  readonly now: number;
}) {
  const review = useReview(device);
  const pending = useSetupProgress();
  const [details, setDetails] = useState(false);
  const [switching, setSwitching] = useState(false);
  const agents = connectedAgents(device);
  const status = connectionStatus(device, now);
  const delayed = status === "Disconnected";
  const apps = setupApps(device);
  const remaining = apps.filter((id) => !agents.includes(id));
  const shared = apps.filter(sharedSkills);
  const manage: Manage = (action, id, name) => review?.({ action, kind: "setup", id, name });
  const canReview = Boolean(review);
  const modern = Boolean(device.setup && review);
  const report = [
    device.device,
    device.os,
    device.version,
    device.lastSeenAt,
    device.agents?.map(formatAgentName).join(", "),
    device.setup?.repair.map(formatAgentName).join(", "),
  ]
    .filter(Boolean)
    .join(" · ");
  const heading = "flex flex-wrap items-center justify-between gap-2";
  const panel =
    "flex flex-wrap items-center justify-between gap-4 rounded-xl border border-edge bg-card p-4 text-sm";
  const dot =
    status === "Unknown" ? "bg-muted-foreground" : delayed ? "bg-destructive" : "bg-success";
  function change(id: string) {
    if (!agents.length && device.agents?.length) {
      manage("switch", id, formatAgentName(id));
      return;
    }
    const on = agents.includes(id);
    if (on && agents.length === 1) {
      setSwitching(!switching);
      return;
    }
    setSwitching(false);
    manage(on ? "disable" : "enable", id, formatAgentName(id));
  }
  return (
    <>
      <div className="space-y-4">
        <div className={heading}>
          <h1 className="text-2xl font-bold">My setup</h1>
          <button
            type="button"
            aria-expanded={details}
            onClick={() => setDetails(!details)}
            className="flex cursor-pointer items-center gap-2 rounded-lg py-2 text-xs text-muted-foreground hover:text-primary sm:text-sm"
          >
            <span className={cn("size-2 rounded-full", dot)} />
            {syncText(device, now)}
            <span className="font-medium text-primary">Manage</span>
            <ChevronDownIcon aria-hidden="true" className={cn("size-4", details && "rotate-180")} />
          </button>
        </div>
        {details && (
          <div className={panel}>
            <div className="space-y-0.5">
              <p className="font-medium">
                {device.device.split(":")[0]} · {device.os} · v{device.version}
              </p>
              <p className="text-xs text-muted-foreground">
                Syncs every 15 min
                {device.lastSeenAt && status !== "Unknown" && (
                  <>
                    {" "}
                    · Last report <DateTime value={device.lastSeenAt} />
                  </>
                )}
              </p>
              <p className="text-xs text-muted-foreground">
                Need to troubleshoot? Ask your agent to run{" "}
                <code className="font-mono text-foreground">agent-plugins doctor</code>.
              </p>
            </div>
            <div className="flex flex-wrap items-center gap-2">
              <CopyButton
                label="Copy diagnostics"
                text="Copy diagnostics"
                size="sm"
                value={report}
              />
              {canReview && (
                <Button
                  size="sm"
                  variant="destructive"
                  disabled={!!pending}
                  onClick={() => manage("remove", "agent-plugins", "Agent Plugins")}
                >
                  Uninstall Agent Plugins
                </Button>
              )}
            </div>
          </div>
        )}
        {delayed && canReview && (
          <div className={cn(panel, "border-destructive/30")}>
            <div className="space-y-0.5">
              <p className="text-sm">
                <strong>Sync overdue</strong> — showing last known settings.
              </p>
              <p className="text-xs text-muted-foreground">
                Ask your agent to run{" "}
                <code className="font-mono text-foreground">agent-plugins doctor</code> to diagnose
                connection issues.
              </p>
            </div>
            <Button size="sm" onClick={() => manage("reconnect", "agent-plugins", "Agent Plugins")}>
              Reconnect
            </Button>
          </div>
        )}
      </div>
      {modern ? (
        <section className="space-y-3">
          <div className={heading}>
            <h2 className="text-lg font-semibold">
              {apps.length === 1 ? "AI agent on this computer" : "AI agents on this computer"}
            </h2>
            {pending ? (
              <div className="flex items-center gap-3 text-sm">
                <output>{pending.label}</output>
                {pending.cancel && (
                  <button
                    type="button"
                    onClick={pending.cancel}
                    className="cursor-pointer py-1 font-medium text-primary hover:underline"
                  >
                    Cancel
                  </button>
                )}
              </div>
            ) : (
              !delayed && (
                <button
                  type="button"
                  onClick={() => manage("scan", "agent-plugins", "Agent Plugins")}
                  className="cursor-pointer py-1 text-sm font-medium text-primary hover:underline"
                >
                  Scan again
                </button>
              )
            )}
          </div>
          {!apps.length ? (
            <p className={panel}>
              No supported agents detected. Open your AI agent, then scan again.
            </p>
          ) : (
            <div
              className={cn(
                "grid gap-2 md:gap-3",
                apps.length === 2 ? "md:grid-cols-2" : apps.length > 2 ? "md:grid-cols-3" : "",
              )}
            >
              {apps.map((id) => {
                const on = agents.includes(id);
                if (on && apps.length === 1)
                  return (
                    <div
                      key={id}
                      className="flex items-center gap-3 rounded-xl border border-edge bg-card px-4 py-3 text-sm"
                    >
                      <AppIcon id={id} />
                      <strong>{formatAgentName(id)}</strong>
                      <span className="ml-auto text-muted-foreground">
                        {delayed ? "Last connected" : "Connected"}
                      </span>
                    </div>
                  );
                return (
                  <button
                    key={id}
                    type="button"
                    role="switch"
                    aria-checked={on}
                    aria-label={"Marketplace connection for " + formatAgentName(id)}
                    disabled={delayed || !!pending}
                    onClick={() => change(id)}
                    className={cn(
                      "flex cursor-pointer items-center gap-3 rounded-xl border px-4 py-3 text-left font-semibold transition-colors hover:border-primary disabled:cursor-default disabled:opacity-70 md:py-4 ",
                      on ? "border-primary/45 bg-primary/5" : "border-edge bg-card",
                    )}
                  >
                    <AppIcon id={id} />
                    <span className="flex-1 text-sm">{formatAgentName(id)}</span>
                    <span
                      aria-hidden="true"
                      className={cn(
                        "flex h-5 w-9 shrink-0 items-center rounded-full p-0.5 ",
                        on ? "justify-end bg-primary" : "bg-muted-foreground/65",
                      )}
                    >
                      <span className="size-4 rounded-full bg-card shadow-sm" />
                    </span>
                  </button>
                );
              })}
            </div>
          )}
          {shared.length > 0 && (
            <p className="text-xs text-muted-foreground">
              {shared.length > 1
                ? agentList(shared) + " share a skills folder."
                : agentList(shared) +
                  " uses the shared skills folder. Other compatible agents can also see skills there."}
              {shared.length > 1 && " Turning off a connection won’t hide shared skills."}
            </p>
          )}
          {agents.length > 0 && (
            <p className="text-xs text-muted-foreground">
              You can also ask {agentList(agents, "disjunction")} in chat to find plugins, check
              what’s installed, or troubleshoot connections.
            </p>
          )}
          {!pending && switching && remaining.length > 0 && agents.length === 1 && !delayed && (
            <div className={panel}>
              <p>Choose an agent to replace {agentList(agents)}.</p>
              <div className="flex flex-wrap gap-2">
                {remaining.map((id) => (
                  <Button
                    size="sm"
                    variant="outline"
                    key={id}
                    onClick={() => {
                      setSwitching(false);
                      manage("switch", id, formatAgentName(id));
                    }}
                  >
                    {formatAgentName(id)}
                  </Button>
                ))}
                <Button variant="ghost" size="sm" onClick={() => setSwitching(false)}>
                  Cancel
                </Button>
              </div>
            </div>
          )}
          {!delayed &&
            device.setup?.repair
              .filter((id) => agents.includes(id))
              .map((id) => (
                <div className={panel} key={id}>
                  <p>{formatAgentName(id)} needs its marketplace settings restored.</p>
                  <Button
                    variant="outline"
                    disabled={!!pending}
                    onClick={() => manage("repair", id, formatAgentName(id))}
                  >
                    Repair {formatAgentName(id)}
                  </Button>
                </div>
              ))}
        </section>
      ) : canReview ? (
        <section className="space-y-3 rounded-xl border border-edge bg-card p-5">
          <div className={heading}>
            <h2 className="text-lg font-semibold">
              {agents.length
                ? "Connected to " + agents.map(formatAgentName).join(", ")
                : "No AI agents connected"}
            </h2>
            {pending ? (
              <div className="flex items-center gap-3 text-sm">
                <output>{pending.label}</output>
                {pending.cancel && (
                  <button
                    type="button"
                    onClick={pending.cancel}
                    className="cursor-pointer py-1 font-medium text-primary hover:underline"
                  >
                    Cancel
                  </button>
                )}
              </div>
            ) : (
              !delayed && (
                <button
                  type="button"
                  onClick={() => manage("scan", "agent-plugins", "Agent Plugins")}
                  className="cursor-pointer py-1 text-sm font-medium text-primary hover:underline"
                >
                  Scan again
                </button>
              )
            )}
          </div>
          <p className="text-sm text-muted-foreground">
            Scan again to load agent settings from this computer.
          </p>
        </section>
      ) : (
        <section className="space-y-3 rounded-xl border border-edge bg-card p-5">
          <h2 className="text-lg font-semibold">
            {agents.length
              ? "Connected to " + agents.map(formatAgentName).join(", ")
              : "No AI agents connected"}
          </h2>
          <p>Update Agent Plugins to change agents or uninstall the helper here.</p>
          <SetupGuide upgrade />
        </section>
      )}
      <InstalledPlugins
        delayed={delayed}
        device={device}
        manage={modern && !delayed ? manage : null}
      />
    </>
  );
}

export function InstalledPage(): ReactElement {
  const me = useMe();
  const preferences = usePreferences();
  const restorePackage = useRestorePackage();
  const catalog = useCatalog();
  const byId = new Map(catalog.data?.packages.map((p) => [p.id, p]));
  const declinedPackages = preferences.data?.exclusions ?? [];
  const devices = me.data?.devices ?? [];
  const primary = primaryDevice(me.data);
  const [selectedDeviceId, setSelectedDeviceId] = useState<string | null>(null);
  const activeDevice =
    (selectedDeviceId ? devices.find((d) => d.device === selectedDeviceId) : null) ?? primary;
  const upgrade = needsUpgrade(me.data);
  const [restoringIds, setRestoringIds] = useState<ReadonlySet<string>>(() => new Set());
  const [now, setNow] = useState(() => Date.now());
  const { refetch } = me;
  useEffect(() => {
    const timer = window.setInterval(
      () => {
        setNow(Date.now());
        if (document.visibilityState === "visible") void refetch({ cancelRefetch: false });
      },
      activeDevice ? 60000 : 5000,
    );
    return () => window.clearInterval(timer);
  }, [refetch, activeDevice]);
  return (
    <div className="mx-auto max-w-4xl space-y-8">
      {me.isLoading ? (
        <Skeleton className="h-52" />
      ) : me.isError ? (
        <div className="flex flex-wrap items-center gap-4">
          <p role="alert">We couldn’t load your setup.</p>
          <RefreshButton label="Try again" checks={{ connection: me.refetch }} />
        </div>
      ) : (activeDevice?.agents?.length || activeDevice?.setup) && !upgrade ? (
        <>
          {devices.length > 1 && (
            <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-edge bg-card px-4 py-3 text-sm">
              <label htmlFor="setup-device" className="font-medium">
                Connected computer
              </label>
              <NativeSelect
                id="setup-device"
                value={activeDevice.device}
                onChange={(e) => setSelectedDeviceId(e.target.value)}
              >
                {devices.map((d) => (
                  <NativeSelectOption key={d.device} value={d.device}>
                    {d.device.split(":")[0]} · {deviceDisplayLabel(d)}
                  </NativeSelectOption>
                ))}
              </NativeSelect>
            </div>
          )}
          <ConnectedSetup
            key={activeDevice.device}
            device={activeDevice}
            now={Math.max(now, me.dataUpdatedAt)}
          />
        </>
      ) : (
        <>
          <h1 className="text-2xl font-bold">My setup</h1>
          <section className="space-y-4 rounded-xl border border-edge bg-card p-6">
            <h2 className="text-lg font-semibold">
              {upgrade ? "Update Agent Plugins" : "Connect your AI agents"}
            </h2>
            <SetupGuide upgrade={upgrade} />
          </section>
        </>
      )}
      {preferences.isError && (
        <p role="alert">Couldn't load hidden plugins. Check your connection to retry.</p>
      )}
      {declinedPackages.length > 0 && (
        <section className="space-y-3">
          <div>
            <h2 className="text-lg font-semibold">Hidden plugins ({declinedPackages.length})</h2>
            <p className="text-sm text-muted-foreground">
              These plugins stay hidden from search and suggestions even when updated.
            </p>
          </div>
          <div className="divide-y rounded-xl border border-edge bg-card px-6">
            {declinedPackages.map((id) => {
              if (catalog.isLoading)
                return (
                  <div key={id} className="py-3.5">
                    <Skeleton className="h-10 w-full" />
                  </div>
                );
              const pkg = byId.get(id);
              return (
                <div key={id} className="flex flex-wrap items-center justify-between gap-3 py-3.5">
                  <div className="min-w-0">
                    <div className="font-medium">{pkg?.name ?? id}</div>
                    <div className="font-mono text-xs text-muted-foreground">{id}</div>
                  </div>
                  <Button
                    type="button"
                    size="sm"
                    variant="outline"
                    disabled={restoringIds.has(id)}
                    onClick={() => {
                      if (restoringIds.has(id)) return;
                      setRestoringIds((prev) => new Set(prev).add(id));
                      void restorePackage
                        .mutateAsync(id)
                        .then(() =>
                          toast.add({
                            title: `Restored ${pkg?.name ?? id} to search results.`,
                            type: "success",
                          }),
                        )
                        .catch((err) =>
                          toast.add({
                            title: err instanceof Error ? err.message : "Could not restore plugin.",
                            type: "destructive",
                          }),
                        )
                        .finally(() => {
                          setRestoringIds((prev) => {
                            const next = new Set(prev);
                            next.delete(id);
                            return next;
                          });
                        });
                    }}
                  >
                    {restoringIds.has(id) ? "Restoring…" : "Restore"}
                  </Button>
                </div>
              );
            })}
          </div>
        </section>
      )}
    </div>
  );
}
