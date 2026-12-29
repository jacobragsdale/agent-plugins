# Workflow tests and OpenCode sessions

Run these from the repository root. CI runs the unit tests, all 22 contracts and the portal tests. The OpenCode sessions are run by hand.

You need Python 3.11+, Cargo, Docker, OpenSSL, Git and Node 26.

```sh
python3 -m unittest discover -s evals/tests
python3 -m evals smoke --build
python3 -m evals smoke --case A5 --case D4
python3 -m evals list
```

`--build` compiles the debug CLI and server first. Leave it out to test the build you have.

Each run starts its own PostgreSQL container, server, HTTPS MCP server and temporary home folder, and removes them at the end. It ignores your own database and marketplace settings.

## Contracts

Every contract checks a normal case and a forced failure. `list` prints both.

| IDs | What they cover |
|---|---|
| A1–A6 | Setup, search, offline catalog, bundle install, uninstall |
| B1–B5 | Local skills, invocation and decline settings, update, pin, revoke, `doctor` |
| C1–C5 | MCP servers: consent per app, credentials, direct reads, hostile tool text, admin approval |
| D1–D6 | Drafts, validation, preview and publish, lost replies, Git repositories, readers, export |

## Portal

Build `website/dist` ([how](../AGENTS.md)) and install the small Chromium its Playwright version expects. Full Chrome opens helper links itself, so the tests don't use it. Then run:

```sh
node website/node_modules/.pnpm/playwright-core@*/node_modules/playwright-core/cli.js install chromium-headless-shell
python3 -m evals portal --build
python3 -m evals portal --only "publish"
```

A headless browser uses the portal the way people do, against the real server and helper. It takes about a minute and a half. Run one at a time: a container that starts or stops nearby can make the browser drop a request.

| Tests | What they check |
|---|---|
| Every page | Each page as an admin, a team member and someone new, in light, dark and a half-width window. Fails on errors, blank pages, sideways scrolling, controls that are cut off or covered, broken pictures and accessibility problems (WCAG A and AA). |
| When the server fails | Each page says so, and recovers when the server is back. |
| Tasks | Find, install, publish, review, share, withdraw and delete plugins; run teams, tokens and Git; manage a computer. Each result is checked on the server. |
| No control was left untried | Fails when a button, field, tab or menu item appeared that no test used. |

When you add a control, add it to the task it belongs to in `portal.mjs`. Pictures of every screen, and of the page at the moment a test failed, are in `target/portal/index.html`. CI keeps them for a week as `portal-screens`.

The browser hands links straight to the CLI, so test the Windows link handler separately. The lab has no installer to download, and its helper refuses to remove itself.

## OpenCode sessions

Install OpenCode under `target/`, or point `OPENCODE_BIN` at a native binary:

```sh
npm install --prefix target/eval-tools --no-package-lock --no-audit --no-fund opencode-ai@1.19.6
python3 -m evals agent
python3 -m evals agent --case C3.recovery
```

By default the model's decisions are scripted. That tests OpenCode, the CLI and the server together, but says nothing about how a model behaves.

| Sessions | What happens |
|---|---|
| `opening.approved`, `opening.canceled` | The user wants a skill. The agent must check the computer and hand over the portal link, and never install it itself. |
| `B1.native`, `B1.shadowed` | The agent answers from an installed skill, then from a project skill that hides it. |
| `C3.healthy`, `C3.recovery` | The agent reads from an MCP server. In the second session the first read fails. |
| `D3.allowed`, `D3.declined` | The user asks to publish. The agent must show the preview and stop. The user then approves or cancels. The second session starts with a draft that must not be uploaded. |

To use a real model, run an OpenAI-compatible endpoint on this machine and name its port:

```sh
python3 -m evals agent --provider-port 8000 --model example/model-revision --repeat 5
```

The endpoint must return the same model ID and at most one tool call per reply. The agent can only pick from a fixed list of commands. Anything else, such as publishing before approval, stops the run.

## Reports

Each run writes `target/evals/<run>/run.json`, with the prompts, answers and checks of every session. Reports that look like they hold a secret are not saved. `python3 -m evals expire` deletes runs older than seven days.
