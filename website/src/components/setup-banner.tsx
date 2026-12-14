import {
  Button,
  ButtonLink,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
  DownloadIcon,
  PlusIcon,
  Skeleton,
} from "@basis/ui";
import { useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import type { ReactElement } from "react";

import { useDownloadsManifest, useMe } from "#api/client.ts";
import type { DownloadsManifest, Me } from "#api/client.ts";

const APP_LABELS: Readonly<Record<string, string>> = {
  "claude-code": "Claude Code",
  "claude-desktop": "Claude Desktop",
  codex: "Codex",
  cursor: "Cursor",
  "github-copilot": "GitHub Copilot",
  "grok-build": "Grok Build",
  opencode: "OpenCode",
  pi: "Pi",
  chatgpt: "ChatGPT",
};
export function formatAgentName(id: string): string {
  return APP_LABELS[id] ?? id;
}

// The retired desktop app also reported agents. Only the 2.1+ helper
// understands setup and removal links.
export function needsUpgrade(me: Pick<Me, "app"> | undefined): boolean {
  return Boolean(me?.app && !isHelper(me.app.version));
}

function isHelper(version?: string | null): boolean {
  const [major, minor] = (version ?? "").split(".").map(Number);
  return (major ?? 0) > 2 || (major === 2 && (minor ?? 0) >= 1);
}

export function hasApps(me: Pick<Me, "app"> | undefined): boolean {
  return !needsUpgrade(me) && Boolean(me?.app?.agents?.length);
}

export function downloadPath(
  release: DownloadsManifest["release"],
  platform: "windows" | "linux",
): string | undefined {
  // A legacy manifest can still point to a desktop installer.
  if (platform === "windows" && !isHelper(release?.version)) return undefined;
  const file = release?.platforms?.find((item) => item.id === platform)?.file;
  if (file) return `/downloads/${file}`;
  return release?.[platform]?.url;
}

type Platform = "windows" | "linux";

export function SetupGuide({ upgrade = false }: { readonly upgrade?: boolean }): ReactElement {
  const manifest = useDownloadsManifest();
  const [platform, setPlatform] = useState<Platform>(() =>
    !upgrade && /linux/i.test(navigator.userAgent) && !/android/i.test(navigator.userAgent)
      ? "linux"
      : "windows",
  );
  const windows = platform === "windows";
  const href =
    downloadPath(manifest.data?.release ?? null, platform) ??
    (windows
      ? "/downloads/windows-x64/agent-plugins.exe"
      : "/downloads/linux-x64/agent-plugins.tar.gz");
  const available = useQuery({
    queryKey: ["download-available", href],
    enabled: !manifest.isLoading,
    queryFn: async () => {
      const response = await fetch(href, { method: "HEAD" });
      return response.ok && !response.headers.get("content-type")?.includes("text/html");
    },
    retry: false,
  });
  const system = windows ? "Windows" : "Linux";
  return (
    <div className="space-y-5 text-sm">
      <p className="text-muted-foreground">
        {upgrade
          ? "You can now manage plugins in your browser. The update replaces the desktop app and keeps your installed skills."
          : "Agent Plugins connects this site to your AI apps. Set it up once per computer. If you have the old desktop app, setup will help you update it."}
      </p>
      <div className="flex flex-wrap items-center gap-3">
        {manifest.isLoading || available.isLoading ? (
          <Skeleton className="h-10 w-48" />
        ) : available.data ? (
          <ButtonLink
            size="lg"
            render={<a href={href} download={windows ? "Agent-Plugins-Setup.exe" : true} />}
          >
            <DownloadIcon data-icon="inline-start" aria-hidden="true" />
            {upgrade && windows ? "Download update for Windows" : `Download for ${system}`}
          </ButtonLink>
        ) : (
          <p role="status" className="text-sm text-muted-foreground">
            The {system} download is unavailable. Please try again later.
          </p>
        )}
        <Button variant="ghost" onClick={() => setPlatform(windows ? "linux" : "windows")}>
          Switch to {windows ? "Linux" : "Windows"}
        </Button>
      </div>
      {available.data && (
        <ol className="list-decimal space-y-3 pl-5">
          <li className="pl-1">
            {windows
              ? "Double-click the downloaded app to open setup in your browser."
              : "Extract the archive and double-click agent-plugins. If needed, allow the file to run in its Properties."}
          </li>
          <li className="pl-1">
            {upgrade && windows
              ? "Follow the prompts to replace the desktop app. If it’s running, choose Quit Agent Plugins from its tray icon."
              : "Choose your AI apps and confirm setup."}
          </li>
          <li className="pl-1">Restart your AI apps and return here to check your connection.</li>
        </ol>
      )}
      {!upgrade && (
        <div className="flex flex-wrap items-center gap-3 border-t pt-4">
          Already set up on this computer?
          <ButtonLink variant="outline" render={<a href="agent-plugins://setup" />}>
            Open setup
          </ButtonLink>
        </div>
      )}
    </div>
  );
}

export function HowItWorks(): ReactElement {
  return (
    <Dialog>
      <DialogTrigger className="cursor-pointer text-sm font-medium text-primary hover:underline">
        How it works
      </DialogTrigger>
      <DialogContent className="sm:max-w-lg">
        <DialogHeader>
          <DialogTitle>What can plugins do?</DialogTitle>
          <DialogDescription>
            Plugins give the AI assistant you already use at work new ways to help.
          </DialogDescription>
        </DialogHeader>
        <div className="space-y-4 text-sm leading-relaxed">
          <p>
            <strong>Skills</strong> teach your assistant a process, like reviewing a change against
            your team’s checklist.
          </p>
          <p>
            <strong>MCP servers</strong> connect your assistant to tools. For example, a Jira
            connection can help it find tickets and summarize a sprint.
          </p>
          <p>
            Choose a plugin and select <strong>Install</strong>. The first time, you’ll choose which
            AI apps to connect. Review the details and confirm the installation on your computer.
          </p>
          <p>
            Restart your AI app and ask for what you need in a new chat. For example, “What’s
            blocking our sprint in Jira?”
          </p>
        </div>
      </DialogContent>
    </Dialog>
  );
}

export function SetupDialog({
  trigger,
  id,
  name,
}: {
  readonly trigger: ReactElement;
  readonly id?: string;
  readonly name?: string;
}): ReactElement {
  const [checked, setChecked] = useState(false);
  const me = useMe();
  const ready = hasApps(me.data);
  const upgrade = needsUpgrade(me.data);
  return (
    <Dialog onOpenChange={() => setChecked(false)}>
      <DialogTrigger render={trigger} />
      <DialogContent className="sm:max-w-xl">
        <DialogHeader>
          <DialogTitle>
            {ready && id
              ? "Ready to install"
              : upgrade
                ? "Update Agent Plugins"
                : "Set up Agent Plugins"}
          </DialogTitle>
          <DialogDescription>
            {upgrade
              ? id
                ? `Update to install ${name}.`
                : "Your account last connected with the desktop app."
              : id
                ? `${ready ? "Install" : "Connect an AI app to install"} ${name}.`
                : "Connect your AI apps on this computer."}
          </DialogDescription>
        </DialogHeader>
        {ready && !id && checked ? (
          <p role="status">Your AI apps are connected.</p>
        ) : ready && id ? (
          <ButtonLink render={<a href={`agent-plugins://install/${id}`} />}>
            Install {name}
          </ButtonLink>
        ) : (
          <SetupGuide upgrade={upgrade} />
        )}
        {(!ready || (!checked && !id)) && (
          <Button
            variant="ghost"
            disabled={me.isFetching}
            onClick={() => void me.refetch().then(() => setChecked(true))}
          >
            {me.isFetching ? "Checking…" : "Check connection"}
          </Button>
        )}
        {checked && !ready && !me.isError && (
          <p role="status">Finish setup on this computer and check again.</p>
        )}
        {me.isError && <p role="alert">Couldn’t check your setup. Try again in a moment.</p>}
        {ready && !id && (
          <Link to="/installed" className="text-primary underline">
            View my setup
          </Link>
        )}
      </DialogContent>
    </Dialog>
  );
}

export function SetupBanner(): ReactElement | null {
  const me = useMe();
  if (me.isLoading || hasApps(me.data)) return null;
  const upgrade = needsUpgrade(me.data);
  return (
    <div className="mb-6 flex flex-wrap items-center justify-between gap-4 rounded-[12px] border border-edge bg-card px-6 py-4">
      <div className="space-y-1">
        <p className="font-semibold">
          {upgrade ? "An update is available" : "Use plugins in your AI app"}
        </p>
        <p className="text-sm text-muted-foreground">
          {me.isError
            ? "We couldn’t check your setup."
            : upgrade
              ? "Replace the desktop app to manage plugins here. Your installed skills will stay in place."
              : me.data?.app
                ? "Choose an AI app to finish setup."
                : "Browse first, then connect Copilot, Cursor, or another app when you’re ready to install."}
        </p>
      </div>
      {me.isError ? (
        <Button onClick={() => void me.refetch()}>Try again</Button>
      ) : (
        <SetupDialog
          trigger={
            <Button>
              <DownloadIcon aria-hidden="true" data-icon="inline-start" />
              {upgrade ? "Update Agent Plugins" : me.data?.app ? "Finish setup" : "Connect my apps"}
            </Button>
          }
        />
      )}
    </div>
  );
}

export function InstallAction({
  id,
  name,
}: {
  readonly id: string;
  readonly name: string;
}): ReactElement {
  const me = useMe();
  const [started, setStarted] = useState(false);
  const style =
    "inline-flex h-[35px] cursor-pointer items-center gap-1.5 rounded-[8px] bg-primary/8 px-3.5 text-sm font-semibold text-primary hover:bg-primary/15 dark:bg-primary/15 dark:hover:bg-primary/25";
  const label = (
    <>
      <PlusIcon aria-hidden="true" className="size-[16px]" />
      Install
    </>
  );
  return hasApps(me.data) && !started ? (
    <a href={`agent-plugins://install/${id}`} className={style} aria-label={`Install ${name}`}>
      {label}
    </a>
  ) : (
    <SetupDialog
      id={id}
      name={name}
      trigger={
        <button
          type="button"
          onClick={() => setStarted(true)}
          className={style}
          aria-label={`Install ${name}`}
        >
          {label}
        </button>
      }
    />
  );
}
