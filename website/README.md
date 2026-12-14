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

Use the [local marketplace server](../server/README.md) for browser testing. Its development configuration seeds an empty database with sample plugins and a connected account. The built portal exchanges credentials at `/api/v2/auth/token`. Test first visits with a separate account that has no app reports.

## Portal behavior

- Routes live in `src/routes.tsx`. Search, plugin type, filters, and sort order survive navigation through the URL.
- Keep `src/api/client.ts` in sync with the Rust routes. Markdown renders as a document and Monaco only previews code. Publishing uses a text area or a file upload.
- Test **Connect my apps** with and without downloads. The marketplace checks availability before it offers a file. Setup and installation confirmations run locally on the workstation.
