import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

const host = process.env["TAURI_DEV_HOST"];

// https://vite.dev/config/
export default defineConfig({
  plugins: [react()],

  // Vite options tailored for Tauri development and only applied in `tauri dev` or `tauri build`
  //
  // 1. prevent Vite from obscuring rust errors
  clearScreen: false,
  // 2. tauri expects a fixed port, fail if that port is not available
  server: {
    port: 1420,
    strictPort: true,
    host: host ?? false,
    ...(host === undefined ? {} : { hmr: { protocol: "ws", host, port: 1421 } }),
    watch: {
      // 3. tell Vite to ignore watching `src-tauri`
      ignored: ["**/src-tauri/**"]
    }
  },
  build: {
    // The webview loads the bundle from the local filesystem, so there is no
    // request to save by splitting it — one script and one stylesheet start
    // parsing immediately instead of waiting on a discovery round trip.
    cssCodeSplit: false,
    // Every Tauri webview supports module preloading natively, so the polyfill
    // is dead weight in the critical path.
    modulePreload: { polyfill: false },
    sourcemap: false,
    // Gzipping the output to print a size nobody reads adds seconds to a build
    // whose artifacts are never served over HTTP.
    reportCompressedSize: false,
    rollupOptions: { output: { entryFileNames: "assets/[name]-[hash].js", assetFileNames: "assets/[name]-[hash][extname]" } }
  },
  esbuild: { legalComments: "none" }
});
