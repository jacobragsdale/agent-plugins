import { basisPlugins, basisPreset, basisTest } from "@basis/ui/preset";
import { defineConfig } from "vite-plus";

export default defineConfig({
  ...basisPreset(),
  plugins: basisPlugins(),
  // The editor loads Base UI outside the prebundled entry. Chromium needs ESM for both CommonJS shims.
  optimizeDeps: {
    include: [
      "@basis/ui > @base-ui/react > use-sync-external-store/shim",
      "@basis/ui > @base-ui/react > use-sync-external-store/shim/with-selector",
    ],
  },
  test: await basisTest(),
});
