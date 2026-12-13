# Agent Plugins Web Portal (`website/`)

Standalone `@basis/ui` + React 19 + TanStack Router + TanStack Query web portal for the Agent Plugins marketplace. Built with Vite+ (`vp`) on Node 26 and embedded into `/app/wwwroot` by [server/Dockerfile](../server/Dockerfile).

> Detached from the root `pnpm-workspace.yaml` so the Tauri desktop app (Node 22, pnpm 11) and the portal (Node 26, pnpm 12 / Vite+) keep independent toolchains.

## Local development

Prerequisites: Node 26, Vite+ (`vp`), and a packed `@basis/ui` tarball at `~/dev/basis-ui-dist/basis-ui.tgz` (pinned by `.basis-ui-commit`).

```bash
cd website
vp install -- --config.pnpmfile=../scripts/website-pnpmfile.cjs
vp dev                         # fixture-backed dev server (no live API needed)
```

To run against the [local Rust server](../server/README.md), run

```bash
BASIS_API_URL=http://127.0.0.1:8080 vp dev
```

## Verification & screenshots

```bash
vp fmt                         # format with oxfmt
vp run verify                  # all 10 stages: sync, client, fixtures, config, lint, types, tests, build, budget, suppressions
vp run shot / /p/official/sql-review /help/getting-started --dark
```

## Regenerating the API client

When REST endpoints change, update `server/openapi.json` and pull `/openapi/portal.json` from a running Development API:

```bash
vp run client-pull http://127.0.0.1:8080/openapi/portal.json
```

## Key design choices

- **Read-only Markdown (`@basis/ui/markdown`)**: renders `SKILL.md` (with YAML frontmatter `DescriptionList`), relative archive links, authenticated archive raster images (`GET /api/v2/packages/{ns}/{id}/versions/{v}/file?path=...`), lazy Mermaid diagrams (`diagrams={() => import("mermaid")}`), GitHub Alerts, and one-click **Copy Markdown**.
- **Auth**: `fakeSignIn` in local `vp dev` only; `windowsSignIn({ tokenUrl: "/api/v2/auth/token" })` in production builds (tree-shaken via `import.meta.env.DEV`).
- **Per-route budgets**: enforced by `vp run budget` in [vite.config.ts](vite.config.ts) (`css <= 30 kB` everywhere; Mermaid never downloads on non-Mermaid routes).
