# Agent guide

<!-- basis-ui:begin (written by vp run sync; edit outside the markers) -->

## basis-ui

Look a name up before reading `node_modules` or `openapi.json`: `vp run docs` answers from the installed version and
the app's own API.

```sh
vp run docs NAME              # a component, hook, type or README section, as Select or ApiError: use, props, example
vp run docs --search WORDS    # whatever holds every word: components, props, sections, icons, the API's operations
vp run docs icons             # every icon, by group, under the name to import it by
vp run docs api               # the API's operations in openapi.json: id, method, path and summary
vp run docs api/OPERATION     # one operation: its parameters, body, responses, and the client's hook and mocks
```

This repo's `vite.config.ts` is `@basis/ui`'s preset, so it checks, builds and tests as every basis-ui app does. Every
task's failure is one line that starts with `ERROR`, gives the reason and ends with the fix.

### Checks

```sh
vp install              # once per clone: installs dependencies and the hooks in .vite-hooks/
vp run verify           # formats the app, then every check and one summary; --stage NAME for one, --json for JSON
vp test                 # the tests in headless Chromium; BASIS_TEST_DOM=node vp test runs them in a Node DOM
vp build                # dist/, with FILE.br and FILE.gz beside each built file over 1 KB
vp run budget           # the build, then each route's JavaScript and CSS, signed in, against its budget
vp run doctor           # this machine's setup, and the fix for each problem
```

`vp run verify` is the one command to run after a change: it first formats each file `vp fmt` would rewrite, as
`vp check --fix` does, and names them in one line, so run nothing before it. It then runs every stage to its end,
whatever fails, and prints a line for each stage and, under it, one `ERROR` line for each failure, with its file and
line where the tool gives them, and its fix. `vp run verify --stage lint --stage types` runs those stages alone, and
`--json` prints the report as one line of JSON, the line that starts with `{`: `{ok, stages: [{name, ok, ms, errors:
[{file, line, rule, message, fix}]}]}`, `file`, `line` and `rule` `null` where none is known. Each run is logged in the
clone's git folder, and `vp run verify --log` sums up which stages and rules failed in how many runs.

The commit hook runs `vp staged`, then the stages that take seconds: sync, config, lint, types and suppressions. The
push hook runs `vp run verify`, every stage, the tests in the browser, the build and the budget among them. Both run it
with `--no-format`, as CI runs it, so it writes nothing there, and a file not formatted fails: `vp check --fix` formats
it. Never skip either with `--no-verify`: fix what each `ERROR` line says, and commit or push again.

### The framework's files

`vp run sync` writes the files every basis-ui app shares from the installed `@basis/ui`: `.gitattributes`,
`.gitignore`, `pnpm-workspace.yaml`, the hooks in `.vite-hooks/`, `CLAUDE.md`, the skills in `.agents/skills/` and
their copies in `.claude/skills/`, and this block of `AGENTS.md`. Each opens with a line saying basis-ui manages it, and
`vp run verify` fails when one differs, so never edit them: a change one needs belongs in `@basis/ui`. Write the
repo's own notes in `AGENTS.md`, outside this block's markers, and ignore a file of the app's own in a `.gitignore` in
its folder. The `Dockerfile`, `Caddyfile` and `.dockerignore` are the app's own, a starting point from the template:
edit them as the app's image needs, and write its pipeline. `vp run upgrade` moves
`@basis/ui` and `@basis/parallax` to their latest release, or `vp run upgrade VERSION` to that one, on a tree with
nothing uncommitted: it prints the changelog between the two, runs `vp run sync`, the releases' codemods and
`vp run verify`, and ends with what is left to do by hand. `vp run upgrade --dry-run` shows all of it and changes
nothing.

### The API and fixture mode

- `openapi.json` is the pinned copy of the API's document, and `src/api/generated/` the client generated from it,
  which the app imports through `src/api/client.ts`. `vp run client-pull PATH TAG` copies the document from a clone of
  the API repo at a tag, and `vp run client-pull URL` from a deployed API; both regenerate the client. Never edit
  either by hand.
- `vp dev` serves the app on a port of its own, derived from the folder, in fixture mode: no backend, `/api` answered
  from the records in `.fixtures/`, then the synthetic responses in `fixtures/`, then the generated client's handlers.
  A fixture with `request.body_match`, a part of the request's JSON body, answers only a body that holds it, before
  a fixture of the same request without one: so one `POST` can answer a success and another body a 422.
  `BASIS_API_URL=http://127.0.0.1:8000 vp dev` calls a live API instead, with `/api` removed from each path.
- `vp run shot ROUTE`, such as `vp run shot /` or `vp run shot "/positions?book=rates" --dark`, starts its own
  `vp dev`, pictures the route in headless Chromium, writes its screenshot, accessibility tree and console errors to
  `.shots/`, and stops the server: never start `vp dev` for a shot. To drive the app with Playwright, which needs one
  running, start `vp dev` in the background and stop it with `vp run dev-stop`, which stops the process it recorded;
  never stop a server by matching its name, as `pkill -f`, whose pattern matches your own shell and other people's
  servers. The drive-the-app skill says how.
- Skills: build-a-page starts a page from an operation, show-data shows a large table, a pivot or a chart with
  `@basis/parallax`, verify-the-app runs and reads `vp run verify`, and drive-the-app looks at a page.

### Writing the app

- A page is a route in `src/routes.ts`; its `staticData` title and icon put it in the sidebar, the breadcrumbs and the
  command palette. Its component loads with `lazyRouteComponent`, so a page's code, and `@basis/parallax` with it,
  loads only when the page opens. `vp run budget` weighs every route of the router, and holds one without a budget in
  `vite.config.ts` to the largest the app gives; when a route needs more, it names the line to add.
- `vp run new table|page|form NAME --operation ID` starts a page from an operation in `openapi.json`: the page, its
  test, a fixture and its route, which pass `vp run verify` as written. `vp run fixtures new OPERATION [--status 404]`
  writes a fixture whose body the schema accepts, and `vp run fixtures check` checks every fixture against it.
- Numbers stay as the API sends them until they are displayed: never round, scale or format a value before the
  component that shows it, which formats it with `@basis/ui`'s display formats.
- Tests are written with `@basis/ui/testing`, so they run in Chromium and in a Node DOM. A test that needs a real
  browser, such as one of layout or canvas, is named `*.browser.test.ts`, or `.tsx` when it holds JSX, and runs only
  in Chromium.
- `src/routes.test.ts` calls `checkRoutes(routeTree)`: one test for each route, rendered on the fixtures in
  `fixtures/` as `vp dev` answers them, failing with an `ERROR` line on a request nothing answers or only the
  generated handlers answer, an error the page reports, raises as a toast or logs, and what axe finds. A route with a
  parameter opens at a fixture's value for it, or at the sample `checkRoutes(routeTree, { params })` names, and fails
  without one; `{ skip: { ROUTE: "reason" } }` names one whose page cannot be opened in a test. A `GET` fixture no
  page asked for is a `WARNING` line. A route's test reads none of the page's content and presses nothing: a test of
  the page's own does, with `mockApi`, whose `requests` lists what the app sent, and which fails a test on a request
  to `/api` no handler takes. `expectAccessible()` runs the same axe check in any test. Colour contrast and target
  sizes need the page drawn: `vp run shot` checks them.
- `.fixtures/` holds records exported from an API's run store, which hold client data: it is never committed.

### Review

`vp run review` prints a pull request's summary, to paste into it: the commit `vp run verify` passed on, the
versions, the API's operations the change adds, removes or changes, the client's diff, and how many verify runs failed
on the way. `vp run review BRANCH`
compares with the branch the pull request merges into, `origin/main` unless named.

<!-- basis-ui:end -->
