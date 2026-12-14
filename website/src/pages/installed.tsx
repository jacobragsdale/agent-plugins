import {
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
import { PluginIcon } from "#components/package-card.tsx";
import {
  formatAgentName,
  hasApps,
  needsUpgrade,
  SetupDialog,
  SetupGuide,
} from "#components/setup-banner.tsx";

export function InstalledPage(): ReactElement {
  const me = useMe();
  const { data: catalog } = useCatalog();
  const app = me.data?.app;
  const upgrade = needsUpgrade(me.data);
  const ids = app?.installed ?? [];
  const byId = new Map(catalog?.packages.map((pkg) => [pkg.id, pkg]));
  const prompt = "What plugins are available for my team? Show me a few examples.";
  return (
    <div className="mx-auto max-w-[860px] space-y-6">
      <div className="flex flex-wrap items-center justify-between gap-4">
        <h1 className="text-2xl font-bold tracking-heading">My setup</h1>
        <Button variant="outline" onClick={() => void me.refetch()} disabled={me.isFetching}>
          <RefreshCwIcon data-icon="inline-start" aria-hidden="true" />
          {me.isFetching ? "Checking…" : "Check connection"}
        </Button>
      </div>
      {me.isLoading ? (
        <Skeleton className="h-52" />
      ) : me.isError ? (
        <p role="alert">We couldn’t check your setup. Check your connection and try again.</p>
      ) : !app || !hasApps(me.data) ? (
        <section className="space-y-5 rounded-[18px] border border-edge bg-card p-6">
          <h2 className="text-lg font-semibold">
            {upgrade
              ? "Update Agent Plugins"
              : app
                ? "Choose your AI apps"
                : "Connect your AI apps"}
          </h2>
          {app && !upgrade && (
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
              <h2 className="text-lg font-semibold">Connected apps</h2>
              <ButtonLink variant="outline" render={<a href="agent-plugins://setup" />}>
                Open setup
              </ButtonLink>
            </div>
            <ul className="flex flex-wrap gap-5">
              {app.agents?.map((id) => (
                <li key={id} className="flex items-center gap-2 text-sm">
                  <CheckCircle2Icon className="size-5 text-success" aria-hidden="true" />
                  {formatAgentName(id)}
                </li>
              ))}
            </ul>
            <p className="text-sm text-muted-foreground">
              Latest report for your account{app.os && ` from ${app.os}`}
              {app.lastSeenAt && (
                <>
                  {" "}
                  · <DateTime value={app.lastSeenAt} />
                </>
              )}
            </p>
            <SetupDialog trigger={<Button variant="outline">Set up another computer</Button>} />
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
                    </div>
                    <ButtonLink
                      variant="outline"
                      render={<a href={`agent-plugins://uninstall/${id}`} />}
                    >
                      Uninstall
                    </ButtonLink>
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
