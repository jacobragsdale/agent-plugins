import { afterEach, describe, expect, it, vi } from "vite-plus/test";
import {
  detectedAgents as setupApps,
  connectedAgents,
  formatAgentName,
  installedFor,
  pluginAgents,
  connectionTitle,
  agentList,
} from "#agent-choices.ts";
import { connectionStatus } from "#pages/installed.tsx";
import { createReviewController, sealApproval, scanFeedback } from "#components/device-review.tsx";

describe("connection status", () => {
  const now = Date.UTC(2026, 11, 15, 8, 30);
  const device = { device: "PC", agents: ["cursor"] };
  it("allows two missed syncs plus a five-minute grace period", () => {
    const lastSeenAt = new Date(now).toISOString();
    expect(connectionStatus({ ...device, lastSeenAt }, now + 34 * 60000)).toBe("Connected");
    expect(connectionStatus({ ...device, lastSeenAt }, now + 35 * 60000)).toBe("Disconnected");
  });
  it("distinguishes no connected agent from an unknown sync time", () => {
    expect(connectionStatus(null, now)).toBe("Disconnected");
    expect(connectionStatus({ ...device, agents: [] }, now)).toBe("Disconnected");
    expect(
      connectionStatus(
        {
          ...device,
          agents: [],
          setup: { detected: [], repair: [], packages: {} },
          lastSeenAt: new Date(now).toISOString(),
        },
        now + 60_000,
      ),
    ).toBe("Connected");
    expect(connectionStatus(device, now)).toBe("Unknown");
    expect(connectionStatus({ ...device, lastSeenAt: "invalid" }, now)).toBe("Unknown");
  });
});
describe("device approval", () => {
  it("sends a fresh encrypted decision even with no connector settings", async () => {
    const raw = crypto.getRandomValues(new Uint8Array(32));
    const first = await sealApproval(raw, "review", {});
    const second = await sealApproval(raw, "review", {});
    expect(first).not.toBe(second);
    expect(first).toMatch(/^[0-9a-f]{56,}$/);
  });
});

describe("setup agents", () => {
  it("shows only supported detections even when old connections are saved", () => {
    expect(
      setupApps({
        device: "test",
        agents: ["opencode", "cursor"],
        setup: {
          detected: ["github-copilot", "cursor", "pi", "cursor", "unknown"],
          repair: [],
          packages: {},
        },
      }),
    ).toEqual(["cursor", "github-copilot", "pi"]);
  });
  it("drops retired selections with or without a setup report", () => {
    const agents = ["claude-desktop", "cursor", "claude-code"];
    const device = { device: "PC", agents };
    expect(connectedAgents(device)).toEqual(["cursor", "claude-code"]);
    expect(
      connectedAgents({ ...device, setup: { detected: agents, repair: [], packages: {} } }),
    ).toEqual(["cursor", "claude-code"]);
  });
  it("never pretends an unreported agent was detected", () => {
    expect(setupApps({ device: "test", agents: ["cursor"] })).toEqual([]);
  });
  it("shares skills across compatible agents without sharing connector access", () => {
    expect(installedFor(["cursor"], true, "github-copilot")).toBe(true);
    expect(installedFor(["cursor"], false, "github-copilot")).toBe(false);
    expect(installedFor(["cursor"], true, "pi")).toBe(true);
    expect(installedFor(["cursor"], true, "claude-code")).toBe(false);
  });
});

describe("agent-specific feedback", () => {
  it("names a single connection and counts multiple connections", () => {
    expect(connectionTitle(["cursor"])).toBe("Cursor is connected");
    expect(connectionTitle(["cursor", "github-copilot"])).toBe("2 agents are connected");
    expect(agentList(["cursor", "github-copilot"], "disjunction")).toBe("Cursor or GitHub Copilot");
  });
  it("distinguishes a shared skill from a connector approved only in Cursor", () => {
    const agents = ["cursor", "github-copilot", "claude-code"];
    const device = {
      device: "PC",
      agents,
      setup: {
        detected: agents,
        repair: [],
        packages: { "data/report": { apps: ["cursor"], connectors: ["cursor"] } },
      },
    };
    expect(pluginAgents(device, "data/report", true)).toEqual(["cursor"]);
    expect(pluginAgents(device, "data/report", false)).toEqual(["cursor", "github-copilot"]);
    expect(pluginAgents(device, "data/unknown", true)).toEqual([]);
    // Hybrid skill+MCP with revoked connector still exposes agents that have the skill.
    const hybrid = {
      ...device,
      setup: {
        ...device.setup,
        packages: { "data/hybrid": { apps: ["cursor"], connectors: [] } },
      },
    };
    expect(pluginAgents(hybrid, "data/hybrid", true, true)).toEqual(["cursor", "github-copilot"]);
    expect(formatAgentName("chatgpt")).toBe("ChatGPT (Codex)");
  });
  it("describes real scan changes without mistaking a reorder for one", () => {
    expect(scanFeedback(["cursor"], ["cursor"])).toEqual({
      title: "Found Cursor",
      body: "No changes. Cursor is still detected.",
    });
    expect(scanFeedback(["cursor", "codex"], ["codex", "cursor"]).body).toContain("No changes");
    expect(scanFeedback(["codex"], ["cursor"]).body).toContain("Cursor is no longer detected");
    expect(scanFeedback(["codex"], ["cursor"]).body).toContain("Codex is new");
    expect(scanFeedback([], ["cursor"]).title).toBe("No supported agents found");
  });
});

describe("background device review", () => {
  afterEach(() => vi.unstubAllGlobals());

  const target = {
    id: "official/sql-migration-review",
    name: "SQL Migration Review",
    device: "PC:windows",
    kind: "package",
    action: "install",
  } as const;
  const draft = { ...target, apps: ["Cursor"], sharedSkills: true };

  function startReview(changes: Record<string, unknown> = {}) {
    const operations: string[] = [];
    const screens: Parameters<Parameters<typeof createReviewController>[0]>[0][] = [];
    const launch = vi.fn();
    const controller = createReviewController((s) => screens.push(s), vi.fn(), launch);
    vi.stubGlobal("fetch", async (input: Request, init?: RequestInit) => {
      const body = typeof init?.body === "string" ? JSON.parse(init.body) : await input.json();
      operations.push(body.op);
      if (body.op === "start") return Response.json({ session: crypto.randomUUID() });
      if (body.op === "wait" && body.phase === "opening")
        return Response.json({ phase: "checking" });
      if (body.op === "wait" && body.phase === "checking")
        return Response.json({
          phase: "review",
          preview: JSON.stringify({ ...draft, challenge: crypto.randomUUID(), ...changes }),
        });
      if (body.op === "wait") return Response.json({ phase: "done", result: { apps: ["Cursor"] } });
      return Response.json({});
    });
    const ready = controller.begin(target, draft);
    const review = screens[0]?.review;
    if (!review) throw Error("No immediate review");
    return { controller, operations, screens, ready, review };
  }

  it("submits exactly once for an early double click when the live details match", async () => {
    const { controller, operations, screens, ready, review } = startReview();
    try {
      void controller.confirm(review, draft);
      void controller.confirm(review, draft);
      expect(screens.at(-1)?.queued).toBe(true);
      expect(operations).not.toContain("approve");
      await ready;
      expect(operations).toEqual(["start", "wait", "wait", "approve", "wait"]);
      expect(screens.map((s) => s?.phase)).toEqual(["review", "review", "applying", "done"]);
    } finally {
      controller.dispose();
    }
  });

  it("asks again when the connection drops, and approves only once", async () => {
    const { controller, operations, screens, ready, review } = startReview();
    const answer = globalThis.fetch;
    const lost = new Set<string>();
    vi.stubGlobal("fetch", async (input: Request, init?: RequestInit) => {
      const body = JSON.parse(typeof init?.body === "string" ? init.body : "{}");
      const step = body.op === "wait" ? body.phase : body.op;
      if (step !== "approve" && step !== "applying") return answer(input, init);
      if (lost.has(step)) {
        // The first approval arrived. Only its answer was lost.
        return step === "approve"
          ? Response.json({ title: "Already approved" }, { status: 409 })
          : answer(input, init);
      }
      lost.add(step);
      throw new TypeError("Failed to fetch");
    });
    try {
      await ready;
      await controller.confirm(review, draft);
      expect([...lost]).toEqual(["approve", "applying"]);
      expect(operations).toEqual(["start", "wait", "wait", "wait"]);
      expect(screens.at(-1)).toMatchObject({ phase: "done", result: { apps: ["Cursor"] } });
      expect(screens.at(-1)?.result?.error).toBeUndefined();
    } finally {
      controller.dispose();
    }
  });

  it.each([
    { apps: ["Cursor", "Codex"] },
    { sharedSkills: false },
    { required: { TOKEN: "Account token" } },
    { risks: ["New server access"] },
  ])("requires another decision when the helper reports %j", async (changes) => {
    const { controller, operations, screens, ready, review } = startReview(changes);
    try {
      void controller.confirm(review, draft);
      await ready;
      expect(screens.at(-1)).toMatchObject({ phase: "review", changed: true, preview: changes });
      await controller.confirm(review, draft);
      expect(operations).not.toContain("approve");
    } finally {
      controller.dispose();
    }
  });

  it("drops a cancelled early click even if session creation completes later", async () => {
    const { controller, operations, screens, ready, review } = startReview();
    void controller.confirm(review, draft);
    controller.close();
    await ready;
    expect(operations).not.toContain("approve");
    expect(screens.at(-1)).toBeNull();
  });

  it("accepts early confirmations when apps arrive in helper order or include ChatGPT", async () => {
    const multiDraft = {
      ...target,
      apps: ["Cursor", "GitHub Copilot", "ChatGPT (Codex)"],
      sharedSkills: true,
    };
    const operations: string[] = [];
    const screens: Parameters<Parameters<typeof createReviewController>[0]>[0][] = [];
    const controller = createReviewController((s) => screens.push(s), vi.fn(), vi.fn());
    vi.stubGlobal("fetch", async (_input: Request, init?: RequestInit) => {
      const body = JSON.parse(typeof init?.body === "string" ? init.body : "{}");
      operations.push(body.op);
      if (body.op === "start") return Response.json({ session: crypto.randomUUID() });
      if (body.op === "wait" && body.phase === "opening")
        return Response.json({ phase: "checking" });
      if (body.op === "wait" && body.phase === "checking")
        return Response.json({
          phase: "review",
          preview: JSON.stringify({
            ...multiDraft,
            apps: ["GitHub Copilot", "Cursor", "ChatGPT (Codex)"],
            challenge: crypto.randomUUID(),
          }),
        });
      if (body.op === "wait") return Response.json({ phase: "done", result: { apps: ["Cursor"] } });
      return Response.json({});
    });
    try {
      const ready = controller.begin(target, multiDraft);
      const review = screens[0]?.review;
      if (!review) throw Error("No immediate review");
      void controller.confirm(review, multiDraft);
      await ready;
      expect(operations).toContain("approve");
      expect(screens.at(-1)?.phase).toBe("done");
    } finally {
      controller.dispose();
    }
  });

  it("does not trigger the 32s launch timeout while the helper is actively checking", async () => {
    vi.useFakeTimers();
    const screens: Parameters<Parameters<typeof createReviewController>[0]>[0][] = [];
    const controller = createReviewController((s) => screens.push(s), vi.fn(), vi.fn());
    let waitCount = 0;
    vi.stubGlobal("fetch", async (_input: Request, init?: RequestInit) => {
      const body = JSON.parse(typeof init?.body === "string" ? init.body : "{}");
      if (body.op === "start") return Response.json({ session: crypto.randomUUID() });
      if (body.op === "wait" && body.phase === "opening")
        return Response.json({ phase: "checking" });
      if (body.op === "wait" && body.phase === "checking") {
        waitCount++;
        if (waitCount === 1) {
          await new Promise((resolve) => setTimeout(resolve, 40_000));
          return Response.json({ phase: "checking" });
        }
        return Response.json({
          phase: "review",
          preview: JSON.stringify({ ...draft, challenge: crypto.randomUUID() }),
        });
      }
      return Response.json({});
    });
    try {
      const ready = controller.begin(target, draft);
      // A real browser needs actual time for its cryptography, which the fake clock would otherwise run past.
      const breathe = () =>
        new Promise((resolve) => {
          const { port1, port2 } = new MessageChannel();
          port1.onmessage = resolve;
          port2.postMessage(null);
        });
      for (let second = 0; second < 45; second++) {
        await vi.advanceTimersByTimeAsync(1000);
        await breathe();
      }
      await ready;
      expect(screens.at(-1)?.phase).toBe("review");
      expect(screens.at(-1)?.result?.error).toBeUndefined();
    } finally {
      controller.dispose();
      vi.useRealTimers();
    }
  });

  it("never applies a reply for a different package", async () => {
    const { controller, operations, screens, ready, review } = startReview({ id: "other/plugin" });
    void controller.confirm(review, draft);
    await ready;
    expect(operations).not.toContain("approve");
    expect(screens.at(-1)?.result?.error).toBeTruthy();
    controller.dispose();
  });
});
