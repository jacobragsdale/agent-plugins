import {
  Badge,
  Button,
  ButtonLink,
  CheckCircle2Icon,
  CopyButton,
  DateTime,
  RefreshCwIcon,
  Skeleton,
} from "@basis/ui";
import { Link } from "@tanstack/react-router";
import type { ReactElement } from "react";

import { useCatalog, useMe } from "#api/client.ts";
import type { ConnectedDevice } from "#api/client.ts";
import { PluginIcon } from "#components/package-card.tsx";
import {
  allInstalledIds,
  deviceDisplayLabel,
  formatAgentName,
  formatEnvironmentName,
  hasApps,
  InstallAction,
  needsUpgrade,
  primaryDevice,
  SetupDialog,
  SetupGuide,
  UninstallAction,
} from "#components/setup-banner.tsx";

export function InstalledPage(): ReactElement {
  const me = useMe();
  const { data: catalog } = useCatalog();
  const app = me.data?.app;
  const upgrade = needsUpgrade(me.data);

  const devices: readonly ConnectedDevice[] =
    me.data?.devices && me.data.devices.length > 0
      ? me.data.devices
      : app
        ? [{ ...app, device: app.os ?? "This computer" }]
        : [];
  const primary = primaryDevice(me.data);

  const ids = [...allInstalledIds(me.data)];
  const byId = new Map(catalog?.packages.map((pkg) => [pkg.id, pkg]));
  const prompt = "What plugins are available for my team? Show me a few examples.";
  const profileLine = [me.data?.title, me.data?.department].filter(Boolean);

  return (
    <div className="mx-auto max-w-[860px] space-y-6">
      <div className="flex flex-wrap items-start justify-between gap-4">
        <div className="space-y-1.5">
          <h1 className="text-2xl font-bold tracking-heading">My setup</h1>
          {profileLine.length > 0 && (
            <div className="flex flex-wrap items-center gap-2">
              {me.data?.department && <Badge variant="secondary">{me.data.department}</Badge>}
              {me.data?.title && (
                <span className="text-sm text-muted-foreground">{me.data.title}</span>
              )}
            </div>
          )}
        </div>
        <Button variant="outline" onClick={() => void me.refetch()} disabled={me.isFetching}>
          <RefreshCwIcon data-icon="inline-start" aria-hidden="true" />
          {me.isFetching ? "Checking…" : "Check connection"}
        </Button>
      </div>

      {me.isLoading ? (
        <Skeleton className="h-52" />
      ) : me.isError ? (
        <p role="alert">We couldn’t check your setup. Check your connection and try again.</p>
      ) : devices.length === 0 || !hasApps(me.data) ? (
        <section className="space-y-5 rounded-[18px] border border-edge bg-card p-6">
          <h2 className="text-lg font-semibold">
            {upgrade
              ? "Update Agent Plugins"
              : devices.length > 0
                ? "Choose your AI apps"
                : "Connect your AI apps"}
          </h2>
          {devices.length > 0 && !upgrade && (
            <ButtonLink render={<a href="agent-plugins://setup" />}>Continue setup</ButtonLink>
          )}
          <SetupGuide upgrade={upgrade} />
          {upgrade && ids.length > 0 && (
            <p className="text-sm text-muted-foreground">
              Last reported plugins · {ids.map((id) => byId.get(id)?.name ?? id).join(", ")}
            </p>
          )}
        </section>
      ) : (
        <>
          <section className="space-y-5 rounded-[18px] border border-edge bg-card p-6">
            <div className="flex flex-wrap items-center justify-between gap-3">
              <div>
                <h2 className="text-lg font-semibold">
                  {devices.length > 1
                    ? `Connected devices (${String(devices.length)})`
                    : "Connected apps"}
                </h2>
                <p className="mt-0.5 text-sm text-muted-foreground">
                  {devices.length > 1
                    ? "Active environments syncing with your account over the last 30 days."
                    : "Your connected AI apps and last sync status."}
                </p>
              </div>
              <div className="flex flex-wrap items-center gap-2">
                <ButtonLink variant="outline" render={<a href="agent-plugins://setup" />}>
                  Open setup
                </ButtonLink>
                <SetupDialog trigger={<Button variant="outline">Set up another computer</Button>} />
              </div>
            </div>

            <div className="divide-y divide-border/60">
              {devices.map((device, idx) => {
                const envLabel = formatEnvironmentName(device.environment);
                const isPrimary = primary?.device === device.device;
                const deviceAgents = device.agents ?? [];
                const deviceInstalledCount = device.installed?.length ?? 0;
                return (
                  <div
                    key={`${device.device}-${device.environment ?? ""}-${String(idx)}`}
                    className="space-y-3 py-4 first:pt-0 last:pb-0"
                  >
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex flex-wrap items-center gap-2">
                        <span className="font-semibold">{device.device}</span>
                        {devices.length > 1 && isPrimary && (
                          <Badge variant="info">This computer</Badge>
                        )}
                        {envLabel && <Badge variant="secondary">{envLabel}</Badge>}
                        {device.os && device.os !== device.device && (
                          <span className="text-xs text-muted-foreground">{device.os}</span>
                        )}
                        {device.version && (
                          <span className="font-mono text-xs text-muted-foreground">
                            v{device.version}
                          </span>
                        )}
                      </div>
                      <span className="text-xs text-muted-foreground">
                        {device.lastSeenAt ? (
                          <>
                            Last synced <DateTime value={device.lastSeenAt} />
                          </>
                        ) : (
                          "Sync status unavailable"
                        )}
                        {deviceInstalledCount > 0 && ` · ${String(deviceInstalledCount)} installed`}
                      </span>
                    </div>

                    {deviceAgents.length > 0 ? (
                      <ul className="flex flex-wrap gap-x-5 gap-y-2">
                        {deviceAgents.map((agentId) => (
                          <li key={agentId} className="flex items-center gap-1.5 text-sm">
                            <CheckCircle2Icon
                              className="size-4 shrink-0 text-success"
                              aria-hidden="true"
                            />
                            {formatAgentName(agentId)}
                          </li>
                        ))}
                      </ul>
                    ) : (
                      <p className="text-xs text-muted-foreground">
                        No AI apps selected on this device yet.
                      </p>
                    )}
                  </div>
                );
              })}
            </div>
          </section>

          <section className="space-y-3">
            <h2 className="text-lg font-semibold">Installed plugins ({ids.length})</h2>
            <div className="divide-y rounded-[18px] border border-edge bg-card px-6">
              {ids.length === 0 && (
                <p className="py-6 text-sm">
                  Your plugins will appear here.{" "}
                  <Link to="/" className="text-primary underline">
                    Browse plugins
                  </Link>
                </p>
              )}
              {ids.map((id) => {
                const pkg = byId.get(id);
                const [ns, slug] = id.split("/");
                const onDevices =
                  devices.length > 1 ? devices.filter((d) => (d.installed ?? []).includes(id)) : [];
                const onThisComputer =
                  devices.length <= 1 || (primary ? (primary.installed ?? []).includes(id) : true);
                const otherDevices = primary
                  ? onDevices.filter((d) => d.device !== primary.device)
                  : [];
                return (
                  <div key={id} className="flex flex-wrap items-center justify-between gap-4 py-5">
                    {pkg && <PluginIcon pkg={pkg} />}
                    <div className="min-w-[140px] flex-1">
                      {ns && slug ? (
                        <Link
                          to="/p/$ns/$pkg"
                          params={{ ns, pkg: slug }}
                          className="font-semibold wrap-anywhere hover:underline"
                        >
                          {pkg?.name ?? id}
                        </Link>
                      ) : (
                        id
                      )}
                      <p className="line-clamp-2 text-sm text-muted-foreground">
                        {pkg?.description}
                      </p>
                      {onDevices.length > 0 && (
                        <div className="mt-1.5 flex flex-wrap items-center gap-1.5">
                          {onThisComputer ? (
                            <Badge variant="info">This computer</Badge>
                          ) : (
                            <span className="text-xs text-muted-foreground">
                              Installed on another device:
                            </span>
                          )}
                          {otherDevices.map((d, i) => (
                            <Badge key={`${d.device}-${String(i)}`} variant="outline">
                              {deviceDisplayLabel(d)}
                            </Badge>
                          ))}
                        </div>
                      )}
                    </div>
                    {onThisComputer ? (
                      <UninstallAction id={id} name={pkg?.name ?? id} device={primary?.device} />
                    ) : (
                      <InstallAction id={id} name={pkg?.name ?? id} />
                    )}
                  </div>
                );
              })}
            </div>
          </section>

          <div className="flex items-center justify-between gap-3 rounded-[18px] bg-primary/5 p-6 text-sm">
            <div>
              <h2 className="mb-1 font-semibold">Try asking your assistant</h2>“{prompt}”
            </div>
            <CopyButton value={prompt} label="Copy prompt" />
          </div>
        </>
      )}
    </div>
  );
}
