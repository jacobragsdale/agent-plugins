# Agent Plugins Web Portal (`website/`)

Standalone `@basis/ui` + React 19 + TanStack Router + TanStack Query web portal for the Agent Plugins marketplace. Built with Vite+ (`vp`) on Node 26 and embedded into `/app/wwwroot` by [server/Dockerfile](../server/Dockerfile).

## Development

Use Node 26 and pnpm 12. The build expects a packed Basis UI at `../basis-ui-dist/basis-ui.tgz` relative to the repository root, from the commit in `.basis-ui-commit`. The [CI workflow](../.github/workflows/ci.yml) shows the packing steps.

```sh
cd website
pnpm install --frozen-lockfile --config.pnpmfile=../scripts/website-pnpmfile.cjs
node_modules/.bin/tsc --noEmit
node_modules/.bin/vp build
BASIS_TEST_DOM=node node_modules/.bin/vp test run --maxWorkers=2
```

Use the [local marketplace server](../server/README.md) for browser testing. Its development configuration seeds an empty database with sample plugins and a connected account. The built portal exchanges credentials at `/api/v2/auth/token`. Test first visits with a separate account that has no agent reports.

## Portal behavior

- Routes live in `src/routes.tsx`. Search, plugin type, filters, and sort order survive navigation through the URL.
- Keep `src/api/client.ts` in sync with the Rust routes. Markdown renders as a document and Monaco only previews code. Publish starts with a prompt for a connected agent. Authors can also upload an existing folder, SKILL.md, ZIP or MCP JSON, or register an HTTPS endpoint. See the [action inventory](../docs/ui-review.md).
- Test **Connect my AI agents** with and without downloads. The marketplace checks availability before it offers a file. First setup offers the Windows installer directly. Setup runs locally. From 2.3.3, an explicit theme travels with the download as `-Dark` or `-Light` in the suggested filename. Both use the same signed installer. The default filename and other names use the system theme. The page waits for an agent report on the signed-in account and shows recovery instructions after 45 seconds. It cannot inspect files on the computer. Starting with helper 2.2, the portal shows install and uninstall reviews inline. Older helpers still use a separate confirmation window.
- The portal and helper use authenticated POST requests to `/api/v2/device-review`. Each review lives for up to three minutes in a single server process. Use a single replica for this pilot. Multi-replica deployments need shared session state or routing that keeps the browser and helper on the same instance. A restart interrupts pending reviews.
- The browser passes a fresh key and random session ID to the helper through the OS protocol. Keep full protocol links out of logs. The helper supplies the preview. Approval and any settings are encrypted together with Web Crypto AES-GCM, using the preview as authenticated data. The helper validates the decision before applying the reviewed package locally.

## My setup

Helper 2.3 reports detected agents, missing marketplace settings and plugin bindings on each sync. The page focuses on the primary device. A green dot means the helper checked in recently. It cannot tell whether an AI agent is running. Agent switches use the existing one-shot review protocol. The installer and My setup offer detected agents only. When Cursor and Grok Build are both detected, the existing selection wins, with Cursor as the default. Scans and additions proceed on the original click. Replacements, disconnections, repairs, connector access changes and removals require confirmation.

Open **Manage** beside the sync time to find support information and **Uninstall Agent Plugins**. Full removal checks the currently enrolled executable and installation revision, removes the managed plugins, local state, link registration and sync job, and retires the helper. It preserves shared user environment variables and edited copies. The disconnect report clears this computer from My setup. First installation still requires running the download locally.
