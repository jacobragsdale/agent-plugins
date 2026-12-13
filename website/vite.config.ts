import { basisPlugins, basisPreset, basisTest } from "@basis/ui/preset";
import { defineConfig } from "vite-plus";

export default defineConfig({
  // Per-route gzipped JS/CSS budgets enforced by `vp run budget`.
  // Non-Mermaid routes never download Mermaid; `/help` redirects to `/help/getting-started`, which renders an
  // in-viewport Mermaid flowchart on initial load and lazily fetches Mermaid + layout chunks.
  ...basisPreset({
    budget: {
      "/": { css: 30, js: 315 },
      "/admin": { css: 30, js: 360 },
      "/b/official/onboarding": { css: 30, js: 360 },
      "/bundles": { css: 30, js: 310 },
      "/help": { css: 30, js: 1060 },
      "/help/publish": { css: 30, js: 370 },
      "/library": { css: 30, js: 310 },
      "/mcp": { css: 30, js: 320 },
      "/notifications": { css: 30, js: 300 },
      "/p/official/sql-review": { css: 30, js: 430 },
      "/p/official/sql-review/edit-mcp": { css: 30, js: 380 },
      "/p/official/sql-review/upload": { css: 30, js: 380 },
      "/publish": { css: 30, js: 375 },
      "/publish/mcp": { css: 30, js: 365 },
      "/skills": { css: 30, js: 320 },
      "/teams": { css: 30, js: 315 },
      "/teams/data-team": { css: 30, js: 330 },
      "/teams/data-team/ci": { css: 30, js: 350 },
    },
  }),
  plugins: basisPlugins(),
  test: await basisTest(),
});
