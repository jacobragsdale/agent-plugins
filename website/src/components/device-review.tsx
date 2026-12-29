import {
  Button,
  CheckCircle2Icon,
  CheckIcon,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogHeader,
  DialogTitle,
  isApiError,
  isNetworkError,
  Input,
  Label,
  MinusIcon,
  Skeleton,
  toast,
} from "@basis/ui";
import { useQueryClient } from "@tanstack/react-query";
import { createContext, use, useEffect, useState } from "react";
import type { ReactElement, ReactNode } from "react";
import { deviceReview, keys } from "#api/client.ts";
import type { BundleDetail, Catalog, ConnectedDevice, PackageDetail } from "#api/client.ts";

import {
  agentList,
  connectedAgents,
  formatAgentName,
  isCurrentHelper,
  sharedSkills,
} from "#agent-choices.ts";
import { SlashCommandPill, skillCommands } from "#components/plugin-usage.tsx";

const actions = {
  install: "Install",
  uninstall: "Uninstall",
  enable: "Connect",
  disable: "Disconnect",
  switch: "Switch to",
  repair: "Repair",
  reconnect: "Reconnect",
  remove: "Uninstall",
  scan: "Scan for agents",
  allow: "Allow",
  revoke: "Remove access for",
} as const;
export type SetupAction = Exclude<keyof typeof actions, "install" | "uninstall">;
type Target = {
  action: keyof typeof actions;
  kind: "package" | "bundle" | "setup";
  id: string;
  device: string;
  name: string;
  before?: readonly string[] | undefined;
};
type Preview = Pick<Target, "action" | "kind" | "id" | "device"> & {
  name?: string;
  apps: string[];
  sharedSkills?: boolean;
  count?: number;
  selected?: string[];
  risks?: string[];
  notes?: string[];
  required?: Record<string, string>;
};
// Only the helper knows which settings are already saved on this computer.
// These hints reserve space, never supply input values or grant permission.
type Draft = Preview & {
  pendingServers?: number;
  pendingSettings?: [string, string][];
  commands?: readonly string[];
};

type Result = {
  error?: string;
  warnings?: string[];
  failed?: { id: string; message: string }[];
  completed?: string[];
  detected?: string[];
  apps?: string[];
};
type Reply = {
  phase: "opening" | "checking" | "review" | "applying" | "done";
  preview?: string;
  result?: Result;
};
type Review = {
  target: Target;
  session?: string;
  rawKey: Uint8Array<ArrayBuffer>;
  started: number;
  checkingStarted?: number;
  draft: Draft;
  verified?: { text: string; preview: Preview };
  queued?: boolean;
};
type Screen = {
  review: Review;
  phase: Reply["phase"];
  preview?: Preview;
  result?: Result;
  queued?: boolean;
  changed?: boolean;
};
const ReviewContext = createContext<((target: Target, draft: Draft) => void) | null>(null);

const SetupProgressContext = createContext<{ label: string; cancel: (() => void) | null } | null>(
  null,
);

export function useSetupProgress() {
  return use(SetupProgressContext);
}

type RequestTarget = Omit<Target, "device" | "before"> & {
  memberIds?: readonly string[] | undefined;
  memberNames?: Readonly<Record<string, string>> | undefined;
};

export function useReview(device: ConnectedDevice | null) {
  const open = use(ReviewContext);
  const qc = useQueryClient();
  if (!device || !open || !isCurrentHelper(device.version)) return null;
  return ({ memberIds, memberNames, ...request }: RequestTarget) => {
    const target = { ...request, device: device.device, before: device.setup?.detected };
    const agents = connectedAgents(device);
    const draft: Draft = { ...request, device: device.device, apps: agents.map(formatAgentName) };
    if (target.kind === "setup") {
      draft.selected = agents;
      if (target.action === "remove" && device.installed) draft.count = device.installed.length;
    }
    if (target.action === "install" || target.action === "allow") {
      const catalog = qc.getQueryData<Catalog>(keys.catalog);
      const ids =
        target.kind === "bundle" ? (memberIds ?? []) : [target.id.split("@")[0] ?? target.id];
      const [bundleNs, bundleId] = target.id.split("/");
      const bundle =
        target.kind === "bundle" && bundleNs && bundleId
          ? qc.getQueryData<BundleDetail>(keys.bundle(bundleNs, bundleId))
          : undefined;
      const items = ids.map((id) => {
        const [ns, pkg] = id.split("/");
        return (
          (ns && pkg ? qc.getQueryData<PackageDetail>(keys.pkg(ns, pkg)) : undefined) ??
          bundle?.packages.find((p) => p.id === id) ??
          catalog?.packages.find((p) => p.id === id)
        );
      });
      draft.sharedSkills =
        target.action === "install" &&
        agents.some(sharedSkills) &&
        items.some((item) => item?.components.some((c) => c.kind === "skill"));
      draft.risks = [];
      if (target.kind === "bundle" && ids.length) {
        const names = ids.map((id, i) => memberNames?.[id] ?? items[i]?.name ?? id);
        draft.risks.push(
          `Includes ${ids.length} ${ids.length === 1 ? "plugin" : "plugins"}: ${names.join(", ")}`,
        );
      }
      const settings = new Map<string, string>();
      let pending = 0;
      for (const item of items) {
        if (!item) {
          pending++;
          continue;
        }
        for (const server of item.mcpServers ?? []) {
          // Match risk_detail in the helper, which shows the same line.
          const sends = Object.entries(server.headers ?? {})
            .map(([header, value]) => `${header}: ${value}`)
            .join(", ");
          draft.risks.push(
            `${item.namespace}-${server.name} connects to ${server.url ?? ""}${sends && ` and sends ${sends}`}`,
          );
          if (target.action === "install") {
            for (const field of server.env ?? [])
              if (field.required) settings.set(field.name, field.description || field.name);
          }
        }
      }
      draft.pendingServers = pending;
      draft.pendingSettings = [...settings];
      if (target.action === "install" && target.kind === "package") {
        const pkg = items[0];
        if (pkg && "packageId" in pkg) {
          draft.commands = skillCommands(pkg);
        }
      }
    }
    open(target, draft);
  };
}

function oneClick(target: Target) {
  return target.kind === "setup" && (target.action === "scan" || target.action === "enable");
}

// An early click only covers the facts already on screen. A different agent,
// new warning, missing credential or changed removal scope needs a fresh click.
function sameReview(draft: Preview, live: Preview) {
  const sameSet = (a: string[] = [], b: string[] = []) => {
    const setA = new Set(a);
    const setB = new Set(b);
    return setA.size === setB.size && [...setA].every((item) => setB.has(item));
  };
  return (
    (!live.name || draft.name === live.name) &&
    sameSet(draft.apps, live.apps) &&
    sameSet(draft.selected, live.selected) &&
    Boolean(draft.sharedSkills) === Boolean(live.sharedSkills) &&
    draft.count === live.count &&
    sameSet(draft.risks, live.risks) &&
    !live.notes?.length &&
    !Object.keys(live.required ?? {}).length
  );
}

function strings(value: unknown): value is string[] {
  return Array.isArray(value) && value.every((v) => typeof v === "string");
}

function isPreview(value: unknown, target: Target): value is Preview {
  if (!value || typeof value !== "object") return false;
  return (
    "id" in value &&
    value.id === target.id &&
    "device" in value &&
    value.device === target.device &&
    "action" in value &&
    value.action === target.action &&
    "kind" in value &&
    value.kind === target.kind &&
    "challenge" in value &&
    typeof value.challenge === "string" &&
    (!("name" in value) || typeof value.name === "string") &&
    (!("sharedSkills" in value) || typeof value.sharedSkills === "boolean") &&
    "apps" in value &&
    strings(value.apps) &&
    (target.kind !== "setup" || "selected" in value) &&
    (!("selected" in value) || strings(value.selected)) &&
    (target.action !== "remove" ||
      ("count" in value &&
        typeof value.count === "number" &&
        Number.isSafeInteger(value.count) &&
        value.count >= 0)) &&
    (!("risks" in value) || strings(value.risks)) &&
    (!("notes" in value) || strings(value.notes)) &&
    (!("required" in value) ||
      (value.required !== null &&
        typeof value.required === "object" &&
        Object.values(value.required).every((v) => typeof v === "string")))
  );
}

function hex(bytes: Uint8Array): string {
  return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
}

// Only the app link carries the key. Bind each decision and any local
// settings to the exact preview bytes prepared by this helper instance.
export async function sealApproval(
  rawKey: Uint8Array<ArrayBuffer>,
  text: string,
  settings: Record<string, string>,
): Promise<string> {
  const key = await crypto.subtle.importKey("raw", rawKey, "AES-GCM", false, ["encrypt"]);
  const iv = crypto.getRandomValues(new Uint8Array(12));
  const encoder = new TextEncoder();
  const sealed = await crypto.subtle.encrypt(
    { name: "AES-GCM", iv, additionalData: encoder.encode(text) },
    key,
    encoder.encode(JSON.stringify({ settings })),
  );
  return hex(iv) + hex(new Uint8Array(sealed));
}

function launchReview(session: string, rawKey: Uint8Array) {
  if (!crypto.subtle || !/^[a-f0-9-]{36}$/.test(session)) throw new Error("Review unavailable");
  window.location.assign("agent-plugins://review/" + session + "/" + hex(rawKey));
}

function cancel(review: Review) {
  review.rawKey.fill(0);
  if (review.session)
    void deviceReview({ op: "cancel", session: review.session }).catch(() => undefined);
}

// Keep one review alive across page refreshes of the underlying query data.
// The handler is independent of whether the original button is still mounted.
export function createReviewController(
  setScreen: (screen: Screen | null) => void,
  refresh: () => void,
  launch = launchReview,
) {
  let active: Review | null = null;
  let applying = false;
  let timer: number | undefined;
  function close() {
    if (applying) return;
    if (active) cancel(active);
    window.clearTimeout(timer);
    active = null;
    setScreen(null);
  }

  function finish(review: Review, result: Result) {
    if (active !== review) return;
    applying = false;
    review.rawKey.fill(0);

    active = null;
    window.clearTimeout(timer);
    refresh();
    const success = !result.error && !result.warnings?.length && !result.failed?.length;
    if (success && oneClick(review.target)) {
      const scan =
        review.target.action === "scan" && result.detected
          ? scanFeedback(result.detected, review.target.before)
          : undefined;
      setScreen(null);
      toast.add({
        title: scan?.title ?? resultTitle(review.target),
        description: scan?.body ?? setupSuccess(review.target),
        type: "success",
      });
      return;
    }
    setScreen({ review, phase: "done", result });
    const hasSlashCommand =
      review.target.action === "install" && (review.draft.commands?.length ?? 0) > 0;
    if (success && !hasSlashCommand) timer = window.setTimeout(() => setScreen(null), 2600);
  }

  function connectionTimeout(review: Review) {
    if (active !== review || review.verified) return;
    cancel(review);
    finish(review, {
      error:
        "Agent Plugins didn’t answer. Allow the browser to open the helper, or check My setup on this computer.",
    });
  }

  function checkingTimeout(review: Review) {
    if (active !== review || review.verified) return;
    cancel(review);
    finish(review, {
      error:
        "Agent Plugins took too long to prepare the review. Check your connection and try again.",
    });
  }

  // The helper carries on when the browser loses its connection for a moment. Ask again before giving up on it.
  async function ask<T>(review: Review, request: Record<string, string>): Promise<T> {
    for (let left = 15; ; left--) {
      try {
        return await deviceReview<T>({ ...request, session: review.session });
      } catch (error) {
        if (!isNetworkError(error) || active !== review || !left) throw error;
        await new Promise((resolve) => window.setTimeout(resolve, 1000));
      }
    }
  }

  async function wait(review: Review, phase: Reply["phase"]): Promise<void> {
    if (active === review) {
      const reply = await ask<Reply>(review, { op: "wait", phase });
      if (active !== review) return;
      if (reply.phase === "done" && reply.result) {
        finish(review, reply.result);
        return;
      }
      if (reply.phase === "opening" && Date.now() - review.started > 17000) {
        connectionTimeout(review);
        return;
      }
      if (reply.phase === "checking" && !review.checkingStarted) {
        review.checkingStarted = Date.now();
        window.clearTimeout(timer);
        timer = window.setTimeout(() => checkingTimeout(review), 90000);
      }
      if (reply.phase === "review" && reply.preview) {
        const preview: unknown = JSON.parse(reply.preview);
        if (!isPreview(preview, review.target)) throw new Error("Unexpected preview");
        window.clearTimeout(timer);
        review.verified = { text: reply.preview, preview };
        const changed = !sameReview(review.draft, preview);
        const direct =
          oneClick(review.target) &&
          !preview.risks?.length &&
          !Object.keys(preview.required ?? {}).length;
        if (direct || (review.queued && !changed)) {
          await confirm(review, preview);
          return;
        }
        setScreen({ review, phase: "review", preview, changed: !!review.queued && changed });
        return;
      }
      if (reply.phase !== "opening" && reply.phase !== "checking" && reply.phase !== "applying")
        throw new Error("Review closed");
      if (
        reply.phase === "checking" &&
        review.checkingStarted &&
        Date.now() - review.checkingStarted > 90000
      ) {
        checkingTimeout(review);
        return;
      }
      if (reply.phase === "applying" && Date.now() - review.started > 90000)
        throw new Error("Confirmation unavailable");
      await wait(review, reply.phase);
    }
  }

  async function begin(target: Target, draft: Draft) {
    if (active) return;
    const review: Review = {
      target,
      draft,
      started: Date.now(),
      rawKey: crypto.getRandomValues(new Uint8Array(32)),
    };
    window.clearTimeout(timer);
    active = review;
    setScreen(
      oneClick(target) ? { review, phase: "opening" } : { review, phase: "review", preview: draft },
    );
    timer = window.setTimeout(() => connectionTimeout(review), 32000);
    try {
      const { id, kind, action, device } = target;
      const { session } = await deviceReview<{ session: string }>({
        op: "start",
        id,
        kind,
        action,
        device,
      });
      review.session = session;
      if (active !== review) {
        cancel(review);
        return;
      }
      launch(session, review.rawKey);
      await wait(review, "opening");
      if (review.verified && active === review && !applying) {
        timer = window.setTimeout(
          () => {
            if (active === review && !applying) {
              cancel(review);
              finish(review, { error: "This review expired. Start a new review to continue." });
            }
          },
          Math.max(0, review.started + 175000 - Date.now()),
        );
      }
    } catch {
      if (active !== review) return;
      cancel(review);
      finish(review, { error: "Couldn’t start the review. Check your connection and try again." });
    }
  }

  async function confirm(review: Review, shown: Preview, form?: HTMLFormElement) {
    if (applying || active !== review) return;
    const verified = review.verified;
    if (!verified) {
      if (review.queued) return;
      review.queued = true;
      setScreen({ review, phase: "review", preview: shown, queued: true });
      return;
    }
    // The reply can arrive between a click and React painting the new form.
    if (shown !== verified.preview && !sameReview(shown, verified.preview)) {
      setScreen({ review, phase: "review", preview: verified.preview, changed: true });
      return;
    }
    applying = true;
    window.clearTimeout(timer);
    review.started = Date.now();
    const settings: Record<string, string> = {};
    for (const [name, value] of new FormData(form)) {
      if (typeof value === "string") settings[name] = value;
    }
    form?.reset();
    if (review.target.kind === "setup") settings["confirm"] = review.target.action;
    setScreen({ review, phase: "applying" });
    try {
      const sealed = await sealApproval(review.rawKey, verified.text, settings);
      review.rawKey.fill(0);
      try {
        await ask(review, { op: "approve", sealed });
      } catch (error) {
        // An approval counts once. It may have arrived even though its answer was lost.
        if (!isApiError(error) || error.status !== 409) throw error;
      }
      await wait(review, "applying");
    } catch {
      finish(review, { error: "Couldn’t confirm the result. Check My setup before trying again." });
    }
  }

  function dispose() {
    window.clearTimeout(timer);
    if (active && !applying) cancel(active);
    active = null;
  }
  return { begin, close, confirm, dispose };
}

// Measure the content with its placeholders once, before the first paint.
// Unexpected extra settings scroll within the review instead of recentering
// the dialog under the pointer. The viewport still caps the available height.
function reserveReviewSpace(body: HTMLDivElement | null) {
  if (body && body.scrollHeight) body.style.height = body.scrollHeight + "px";
}

const settingHint = "Encrypted for the helper and saved on this computer.";

function ReviewPlaceholders({ draft }: { readonly draft: Draft }) {
  const fields = draft.pendingSettings ?? [];
  if (!draft.pendingServers && !fields.length) return null;
  return (
    <div aria-hidden="true" className="space-y-4">
      {Array.from({ length: draft.pendingServers ?? 0 }, (_, index) => (
        <div key={index} className="space-y-2 py-1">
          <Skeleton className="h-3 w-5/6" />
          <Skeleton className="h-3 w-2/3" />
        </div>
      ))}
      {fields.map(([key, label]) => (
        <div key={key} className="space-y-2">
          <Label>{label}</Label>
          <Skeleton className="h-9 w-full" />
        </div>
      ))}
      {fields.length > 0 && <p className="text-xs text-muted-foreground">{settingHint}</p>}
    </div>
  );
}

export function DeviceReviewProvider({
  children,
  path,
}: {
  readonly children: ReactNode;
  readonly path: string;
}): ReactElement {
  const qc = useQueryClient();
  const [screen, setScreen] = useState<Screen | null>(null);
  const [controller] = useState(() =>
    createReviewController(setScreen, () => void qc.invalidateQueries({ queryKey: keys.me })),
  );
  const { begin, close, confirm } = controller;
  useEffect(() => controller.dispose, [controller]);
  // Leaving the page cancels unapproved requests, including an early click.
  useEffect(() => close, [close, path]);
  const { phase, preview, result } = screen ?? {};
  const target = screen?.review.target;
  const setup = target?.kind === "setup";

  const removing = target?.action === "uninstall" || target?.action === "remove";
  const action = target ? actions[target.action] : "";
  const name = preview?.name ?? target?.name;
  const heading = target?.action === "scan" ? action : action + " " + target?.name;
  const issues = [
    ...(result?.warnings ?? []),
    ...(result?.failed ?? []).map((f) => f.id + " · " + f.message),
  ];
  const names = [...new Set(result?.apps ?? preview?.apps ?? [])];
  const apps = agentList(names);
  const completed = phase === "done";
  const inSetup =
    target && oneClick(target) && !completed && phase !== "review"
      ? { label: progress(target), cancel: phase === "applying" ? null : close }
      : null;
  useEffect(() => {
    if (!inSetup?.cancel) return undefined;
    function escape(e: KeyboardEvent) {
      if (e.key === "Escape" && !e.defaultPrevented) close();
    }
    window.addEventListener("keydown", escape);
    return () => window.removeEventListener("keydown", escape);
  }, [close, inSetup?.cancel]);
  const title = result?.error
    ? heading + " · Review interrupted"
    : issues.length
      ? target?.name + " · Check the result"
      : completed && target
        ? resultTitle(target)
        : heading + (phase === "review" ? "?" : "");
  return (
    <ReviewContext value={begin}>
      <SetupProgressContext value={inSetup}>{children}</SetupProgressContext>
      {!inSetup && target && screen && (
        <Dialog
          open
          onOpenChange={(open) => {
            if (!open) close();
          }}
        >
          <DialogContent className="flex max-h-dvh flex-col overflow-y-auto sm:max-w-lg">
            <DialogHeader className="shrink-0 wrap-anywhere">
              <DialogTitle>{title}</DialogTitle>
              <DialogDescription className="font-mono text-xs">
                {setup
                  ? target.device.split(":")[0]
                  : target.id + " · " + target.device.split(":")[0]}
              </DialogDescription>
            </DialogHeader>
            {phase === "review" && preview ? (
              <form
                className="flex min-h-0 flex-col gap-4"
                onSubmit={(event) => {
                  event.preventDefault();
                  void confirm(screen.review, preview, event.currentTarget);
                }}
              >
                <div
                  ref={reserveReviewSpace}
                  aria-busy={
                    preview === screen.review.draft &&
                    Boolean(
                      screen.review.draft.pendingServers ||
                      screen.review.draft.pendingSettings?.length,
                    )
                  }
                  className="-mx-1 min-h-12 space-y-4 overflow-y-auto px-1 text-sm wrap-anywhere"
                >
                  {setup ? (
                    <SetupDescription action={target.action} preview={preview} apps={apps} />
                  ) : removing ? (
                    <p className="text-muted-foreground">
                      Removes <strong className="font-medium text-foreground">{name}</strong>
                      {apps ? (
                        <>
                          {" "}
                          from <strong className="font-medium text-foreground">{apps}</strong>
                        </>
                      ) : (
                        " from this computer"
                      )}
                      .
                    </p>
                  ) : (
                    <div className="space-y-1.5">
                      <p className="text-muted-foreground">
                        Installs <strong className="font-medium text-foreground">{name}</strong>
                        {apps && (
                          <>
                            {" "}
                            for <strong className="font-medium text-foreground">{apps}</strong>
                          </>
                        )}
                        .
                      </p>
                      {preview.sharedSkills === true && (
                        <p className="text-xs text-muted-foreground">
                          Uses the shared folder, so other compatible agents can see skills here
                          too.
                        </p>
                      )}
                    </div>
                  )}
                  {preview.risks && preview.risks.length > 0 && (
                    <ul className="space-y-1.5 rounded-lg border border-edge/80 bg-muted/25 px-3.5 py-2.5 text-xs text-muted-foreground">
                      {Array.from(new Set(preview.risks)).map((risk) => (
                        <li key={risk} className="whitespace-pre-line wrap-anywhere">
                          {risk}
                        </li>
                      ))}
                    </ul>
                  )}
                  {preview.notes?.map((note) => (
                    <p key={note} className="text-xs text-muted-foreground wrap-anywhere">
                      {note}
                    </p>
                  ))}
                  {preview === screen.review.draft && (
                    <ReviewPlaceholders draft={screen.review.draft} />
                  )}
                  {screen.changed && (
                    <p role="alert" className="text-sm font-medium">
                      The details changed. Review them before confirming again.
                    </p>
                  )}
                  {preview !== screen.review.draft &&
                    !!screen.review.draft.pendingSettings?.length &&
                    !preview.notes?.length &&
                    !Object.keys(preview.required ?? {}).length && (
                      <p className="text-muted-foreground">
                        No additional settings are needed on this computer.
                      </p>
                    )}
                  {Object.entries(preview.required ?? {}).map(([key, label]) => (
                    <div className="space-y-2" key={key}>
                      <Label htmlFor={"setting-" + key}>{label || key}</Label>
                      <Input
                        id={"setting-" + key}
                        name={key}
                        type="password"
                        autoComplete="off"
                        required
                        maxLength={8192}
                        pattern=".*\S.*"
                      />
                    </div>
                  ))}
                  {Object.keys(preview.required ?? {}).length > 0 && (
                    <p className="text-xs text-muted-foreground">{settingHint}</p>
                  )}
                </div>
                <div className="flex shrink-0 justify-end gap-2">
                  <Button type="button" variant="outline" onClick={close}>
                    Cancel
                  </Button>
                  <Button
                    type="submit"
                    disabled={screen.queued}
                    aria-busy={screen.queued}
                    className="relative h-auto min-w-0 whitespace-normal wrap-anywhere"
                    variant={removing || target.action === "revoke" ? "destructive" : "default"}
                  >
                    {screen.queued && (
                      <span
                        aria-hidden="true"
                        className="absolute size-4 animate-spin rounded-full border-2 border-current border-t-transparent motion-reduce:animate-none"
                      />
                    )}
                    <span className={screen.queued ? "opacity-0" : undefined}>
                      {confirmLabel(target, names)}
                    </span>
                  </Button>
                </div>
              </form>
            ) : completed ? (
              <>
                {result?.error ? (
                  <p role="alert" className="text-sm">
                    {result.error}
                  </p>
                ) : (
                  <output className="block space-y-2 text-sm">
                    {target.kind === "bundle" && result?.completed && (
                      <p>
                        {result.completed.length} of{" "}
                        {result.completed.length + (result.failed?.length ?? 0)} plugins ready on
                        this computer.
                      </p>
                    )}
                    {issues.length > 0 ? (
                      Array.from(new Set(issues)).map((issue) => (
                        <p key={issue} className="wrap-anywhere">
                          {issue}
                        </p>
                      ))
                    ) : (
                      <div className="space-y-2.5">
                        <div className="flex items-center gap-2">
                          <span className="text-success">
                            <CheckCircle2Icon className="size-5 shrink-0" />
                          </span>
                          {removing
                            ? "Removed from this computer."
                            : setup
                              ? setupSuccess(target)
                              : names.length
                                ? target.kind === "package" &&
                                  !screen.review.draft.commands?.length &&
                                  (screen.review.draft.pendingServers || preview?.risks?.length)
                                  ? `Ready in ${agentList(names, "disjunction")}. Tools are available in chat.`
                                  : `Ready in ${agentList(names, "disjunction")}.`
                                : "Check plugin access in My setup."}
                        </div>
                        {!removing &&
                          !setup &&
                          names.length > 0 &&
                          (screen.review.draft.commands?.length ?? 0) > 0 && (
                            <div className="flex flex-wrap items-center gap-2 pl-7">
                              <span className="text-muted-foreground">Run</span>
                              {screen.review.draft.commands?.map((cmd) => (
                                <SlashCommandPill key={cmd} command={cmd} />
                              ))}
                            </div>
                          )}
                      </div>
                    )}
                  </output>
                )}
                <div className="flex justify-end gap-2">
                  {result?.error && (
                    <Button
                      variant="outline"
                      onClick={() => void begin(target, screen.review.draft)}
                    >
                      Try again
                    </Button>
                  )}
                  <Button onClick={close}>{result?.error ? "Close" : "Done"}</Button>
                </div>
              </>
            ) : (
              <>
                <output className="flex items-center gap-3 text-sm">
                  <span
                    aria-hidden
                    className="size-4 shrink-0 animate-spin rounded-full border-2 border-primary border-t-transparent motion-reduce:animate-none"
                  />
                  {progress(target)}
                </output>
              </>
            )}
          </DialogContent>
        </Dialog>
      )}
    </ReviewContext>
  );
}

export function scanFeedback(found: readonly string[], before?: readonly string[]) {
  const title =
    found.length === 0
      ? "No supported agents found"
      : found.length === 1
        ? "Found " + agentList(found)
        : "Found " + found.length + " agents";
  const added = found.filter((id) => !before?.includes(id));
  const missing = before?.filter((id) => !found.includes(id)) ?? [];
  const changes = [
    added.length
      ? agentList(added) + (added.length === 1 ? " is" : " are") + " new to the list."
      : "",
    missing.length
      ? agentList(missing) + (missing.length === 1 ? " is" : " are") + " no longer detected."
      : "",
  ]
    .filter(Boolean)
    .join(" ");
  const body = !found.length
    ? "Open your AI agent once, then scan again."
    : !before
      ? agentList(found) + " detected on this computer."
      : changes ||
        "No changes. " +
          agentList(found) +
          (found.length === 1 ? " is" : " are") +
          " still detected.";
  return { title, body };
}

function confirmLabel(target: Target, names: string[]) {
  switch (target.action) {
    case "scan":
      return actions.scan;
    case "install":
      return names.length
        ? "Install for " + (names.length === 1 ? names[0] : names.length + " agents")
        : "Install";
    case "allow":
      return "Allow in " + formatAgentName(target.id.split("@").at(-1) ?? "");
    case "revoke":
      return "Remove access";
    case "uninstall":
      return "Uninstall plugin";
    default:
      return actions[target.action] + " " + target.name;
  }
}

function progress({ action, name }: Target) {
  if (action === "scan") return "Looking for AI agents on this computer…";
  return (
    {
      install: "Installing ",
      uninstall: "Uninstalling ",
      remove: "Uninstalling ",
      enable: "Connecting ",
      disable: "Disconnecting ",
      repair: "Repairing ",
      switch: "Switching to ",
      reconnect: "Reconnecting ",
      allow: "Allowing connector access for ",
      revoke: "Removing connector access for ",
    }[action] +
    name +
    "…"
  );
}

function resultTitle({ action, name }: Target) {
  switch (action) {
    case "scan":
      return "Agent list refreshed";
    case "enable":
      return name + " connected";
    case "disable":
      return name + " disconnected";
    case "switch":
      return "Switched to " + name;
    case "repair":
      return name + " connection repaired";
    case "reconnect":
      return "Agent Plugins reconnected";
    case "allow":
      return "Connector access allowed";
    case "revoke":
      return "Connector access removed";
    case "install":
      return name + " installed";
    default:
      return name + " uninstalled";
  }
}

function setupSuccess(target: Target) {
  switch (target.action) {
    case "scan":
      return "Showing the agents found on this computer.";
    case "enable":
    case "switch":
      return "You can now install plugins for " + target.name + ".";
    case "disable":
      return "Shared skills may still appear in " + target.name + ".";
    case "repair":
      return "Plugin settings restored for " + target.name + ".";
    case "reconnect":
      return "This computer has checked in.";
    case "allow":
      return target.name + " tools are now active in chat.";
    default:
      return target.name + " no longer has connector access. The plugin stays installed.";
  }
}

function SetupDescription({
  action,
  preview,
  apps,
}: {
  readonly action: Target["action"];
  readonly preview: Preview;
  readonly apps: string;
}) {
  const agent = formatAgentName(preview.id.split("@").at(-1) ?? "");
  switch (action) {
    case "scan":
      return <p className="text-muted-foreground">Scans this computer for supported AI agents.</p>;
    case "enable":
      return (
        <p className="text-muted-foreground">
          Connects <strong className="font-medium text-foreground">{agent}</strong> to the
          marketplace.
        </p>
      );
    case "remove": {
      const targetApps = apps || "your AI agents";
      const pluginCount = preview.count;
      return (
        <div className="space-y-4">
          <div className="space-y-2">
            <p className="text-xs font-semibold uppercase text-muted-foreground">Removes</p>
            <ul className="space-y-1.5 text-sm">
              <li className="flex items-start gap-2">
                <MinusIcon aria-hidden="true" className="mt-0.5 size-4 shrink-0 text-destructive" />
                <span>Agent Plugins helper, background sync, and local settings</span>
              </li>
              {pluginCount !== 0 && (
                <li className="flex items-start gap-2">
                  <MinusIcon
                    aria-hidden="true"
                    className="mt-0.5 size-4 shrink-0 text-destructive"
                  />
                  <span>
                    {pluginCount === undefined
                      ? "All managed plugins"
                      : `${String(pluginCount)} managed ${pluginCount === 1 ? "plugin" : "plugins"}`}
                  </span>
                </li>
              )}
              <li className="flex items-start gap-2">
                <MinusIcon aria-hidden="true" className="mt-0.5 size-4 shrink-0 text-destructive" />
                <span>
                  Marketplace connection from{" "}
                  <strong className="font-medium text-foreground">{targetApps}</strong>
                </span>
              </li>
            </ul>
          </div>

          <div className="space-y-2 border-t border-border/60 pt-3">
            <p className="text-xs font-semibold uppercase text-muted-foreground">Stays untouched</p>
            <ul className="space-y-1.5 text-sm text-muted-foreground">
              <li className="flex items-start gap-2">
                <CheckIcon aria-hidden="true" className="mt-0.5 size-4 shrink-0 text-success" />
                <span>{targetApps}, personal files, environment variables, and your account</span>
              </li>
            </ul>
          </div>

          <p className="text-xs text-muted-foreground">You can reinstall anytime.</p>
        </div>
      );
    }
    case "disable":
    case "switch":
      return (
        <div className="space-y-1.5">
          <p className="text-muted-foreground">
            {action === "switch" ? (
              <>
                Replaces <strong className="font-medium text-foreground">{apps}</strong> with{" "}
                <strong className="font-medium text-foreground">{agent}</strong>.
              </>
            ) : (
              <>
                Disconnects <strong className="font-medium text-foreground">{agent}</strong> from
                the marketplace.
              </>
            )}
          </p>
          <p className="text-xs text-muted-foreground">
            Managed connections are removed from the disconnected agent. Shared skills may still
            appear there.
          </p>
        </div>
      );
    case "allow":
      return (
        <p className="text-muted-foreground">
          Allows <strong className="font-medium text-foreground">{agent}</strong> to use these
          connectors with your account.
        </p>
      );
    case "revoke":
      return (
        <div className="space-y-1.5">
          <p className="text-muted-foreground">
            Removes connector access from{" "}
            <strong className="font-medium text-foreground">{agent}</strong>.
          </p>
          <p className="text-xs text-muted-foreground">The plugin stays installed.</p>
        </div>
      );
    case "repair":
      return (
        <p className="text-muted-foreground">
          Restores marketplace settings for{" "}
          <strong className="font-medium text-foreground">{agent}</strong>.
        </p>
      );
    default:
      return (
        <p className="text-muted-foreground">
          Restores automatic sync and reconnects{" "}
          <strong className="font-medium text-foreground">{apps || "this computer"}</strong>.
        </p>
      );
  }
}
