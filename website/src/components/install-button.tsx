/* Desktop app install/open button with visibility-aware polling of /v2/me that stops immediately on state change. */

import { Button, ButtonLink, CheckIcon, DownloadIcon, ExternalLinkIcon } from "@basis/ui";
import { useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useEffect, useState } from "react";
import type { ReactElement } from "react";

import { getMeQueryKey, useMe } from "#api/client.ts";
import { noop, runAsync } from "#domain/async.ts";
import { appLink, installState } from "#domain/format.ts";

const pollIntervalMs = 3000;
const pollWindowMs = 60_000;

interface InstallButtonProps {
  readonly target: string;
  readonly covers: readonly string[];
  readonly label?: string;
  readonly size?: "sm" | "default";
}

function useInstallPolling(active: boolean, onStop: () => void): void {
  const queryClient = useQueryClient();

  useEffect(() => {
    if (!active) {
      return noop;
    }
    const startedAt = Date.now();
    const timer = globalThis.setInterval(() => {
      if (Date.now() - startedAt >= pollWindowMs) {
        onStop();
        return;
      }
      if (!document.hidden) {
        runAsync(async () => queryClient.invalidateQueries({ queryKey: getMeQueryKey() }));
      }
    }, pollIntervalMs);
    return () => {
      globalThis.clearInterval(timer);
    };
  }, [active, onStop, queryClient]);
}

function buttonLabel(state: string, polling: boolean, label: string): string {
  if (state === "installed") {
    return "Installed";
  }
  return polling ? "Waiting for app…" : label;
}

function InstallButton({
  target,
  covers,
  label = "Install",
  size = "default",
}: InstallButtonProps): ReactElement {
  const me = useMe();
  const state = installState(me.data?.data.app, covers);
  const [pollingFrom, setPollingFrom] = useState<string | null>(null);
  const polling = pollingFrom !== null && pollingFrom === state;

  useInstallPolling(polling, () => {
    setPollingFrom(null);
  });

  if (state === "get" || state === "update") {
    return (
      <ButtonLink variant="secondary" size={size} render={<Link to="/" hash="download" />}>
        <DownloadIcon aria-hidden="true" />
        <span>{state === "get" ? "Get Agent Plugins" : "Update Agent Plugins"}</span>
      </ButtonLink>
    );
  }

  const href = appLink(state === "installed" ? "open" : "install", target);
  const Icon = state === "installed" ? CheckIcon : ExternalLinkIcon;

  return (
    <Button
      type="button"
      variant={state === "installed" ? "secondary" : "default"}
      size={size}
      onClick={() => {
        setPollingFrom(state);
        globalThis.location.assign(href);
      }}
    >
      <Icon aria-hidden="true" />
      <span>{buttonLabel(state, polling, label)}</span>
    </Button>
  );
}

export { InstallButton };
export type { InstallButtonProps };
