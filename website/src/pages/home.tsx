import { SearchIcon, useShortcut, XIcon } from "@basis/ui";
import { useRef } from "react";
import type { ReactElement } from "react";

import { HowItWorks } from "#components/setup-banner.tsx";
import type { Kind } from "#catalog.ts";

const headings = {
  all: ["Discover plugins", "Add skills and tools to the AI agent you use at work."],
  skill: ["Discover skills", "Give your AI agent a process to follow for recurring tasks."],
  mcp: ["Explore MCP servers", "Connect your AI agent to the tools and data your team uses."],
};

export function DiscoverySearch({
  kind,
  agents,
  query,
  onChange,
}: {
  readonly kind: Kind;
  readonly agents: string;
  readonly query: string;
  readonly onChange: (value: string) => void;
}): ReactElement {
  const input = useRef<HTMLInputElement>(null);
  useShortcut("/", "Search plugins", () => input.current?.focus());
  const [heading, fallback] = headings[kind];
  const description = agents
    ? {
        all: "Add skills and tools to " + agents + ".",
        skill: "Give " + agents + " a process to follow for recurring tasks.",
        mcp: "Connect " + agents + " to the tools and data your team uses.",
      }[kind]
    : fallback;
  return (
    <section
      aria-label="Plugin search"
      className="relative isolate overflow-hidden border-b border-edge/60 bg-[linear-gradient(110deg,#e8effb,#f5f8fd_47%,#e5eefb)] px-8 py-9 text-center dark:bg-[linear-gradient(110deg,#132540,#111d31_47%,#172c49)]"
    >
      <img
        src="/discover.svg"
        alt=""
        className="pointer-events-none absolute inset-0 -z-10 size-full dark:opacity-70"
      />
      <h1 className="text-[38px] leading-tight font-[650] tracking-[-0.04em]">{heading}</h1>
      <p className="mt-2 text-base leading-relaxed text-muted-foreground">
        {description} <HowItWorks agents={agents} />
      </p>
      <div
        role="search"
        className="mx-auto mt-6 flex h-[54px] max-w-[640px] items-center gap-3 rounded-[12px] border border-[#c7d4e7] bg-card px-5 shadow-[0_3px_10px_#1e39650a] focus-within:ring-2 focus-within:ring-primary dark:border-border"
      >
        <SearchIcon className="size-[22px] shrink-0 text-muted-foreground" aria-hidden="true" />
        <input
          value={query}
          ref={input}
          aria-label="Search plugins"
          placeholder={
            kind === "skill"
              ? "Find a skill for your task"
              : kind === "mcp"
                ? "Search by tool or system"
                : "What are you trying to do?"
          }
          className="h-full min-w-0 flex-1 bg-transparent text-base outline-none placeholder:text-muted-foreground"
          onChange={(event) => onChange(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Escape") onChange("");
          }}
        />
        {query ? (
          <button
            aria-label="Clear search"
            type="button"
            className="cursor-pointer rounded-pill p-2 hover:bg-muted"
            onClick={() => {
              onChange("");
              input.current?.focus();
            }}
          >
            <XIcon className="size-5" />
          </button>
        ) : (
          <kbd className="rounded-md border border-edge px-2 py-0.5 text-sm text-muted-foreground">
            /
          </kbd>
        )}
      </div>
    </section>
  );
}
