---
metadata:
  basis-ui: "managed by basis-ui: `vp run sync` rewrites it"
name: drive-the-app
description: "See and drive this app's pages in a browser. Use after changing anything an app shows, before saying a page works, and when a page misbehaves in a way tests do not explain: take a shot of a route, or open it with Playwright CLI to click, type and read its console."
---

# Driving the app

A UI change is not done until you have looked at it. The app runs without a backend: `vp dev` serves it in fixture
mode on a port of its own, answering `/api` from `.fixtures/`, `fixtures/` and orval's mocks. `vp run shot` starts
and stops its own `vp dev`, so never start one to take a shot.

## One look at a route: `vp run shot`

```sh
vp run shot /positions                                  # light, compact, 1280 by 800
vp run shot /positions --mode dark --density comfortable
vp run shot /trades/42 --width 390 --wait 2000
vp run shot /positions --selector '#exposure'           # one element, by its CSS selector
vp run shot --all                                       # every route of the router
vp run shot /bonds/US91282CRF04 --all --json            # with a page for /bonds/$security, as one line of JSON
```

`--theme` takes `ink`, the one theme `@basis/ui` ships and the default, so a shot needs no `--theme`. The theme, mode and
density are set through the preferences cookie, as the user menu sets them.

It starts `vp dev` in fixture mode and stops it after, or uses this app's `vp dev` if one is running, and writes five
files to `.shots/` for each route, named after it, with `-dark`, `-comfortable` and `--SELECTOR` added when asked for:

- `positions.png`: the page. Read it, as an image.
- `positions.aria.yml`: the accessibility tree: roles, names and text. Check headings, labels and that the data is
  there.
- `positions.console.txt`: every console error and uncaught exception. The API's 4xx answers the page shows, such as
  a 422 a form places on its fields or a 404 an `ErrorAlert` shows, are listed after them as `shown, not counted`, and
  fail nothing; take the shot with values the API accepts to see the page without them.
- `positions.network.txt`: each request to `/api`, its status, and what answered it: `record` (`.fixtures/`),
  `fixture` (`fixtures/`, with the file), `generated` (orval's mocks), `none` (nothing did: add a fixture) or `live`.
  A page that shows the wrong data, or none, starts here.

  ```text
  GET /api/bonds/US91282CRF04 200 fixture fixtures/bond-US91282CRF04.json
  ```

- `positions.axe.txt`: axe's accessibility check, WCAG 2.2 A and AA and best practices, one `ERROR` line for each
  element at fault, with the rule and the fix.

The task fails on a console error other than those answers, an axe violation, a step it cannot take or a picture that
differs from its baseline, each an `ERROR` line that ends in its fix, with the files still written. `--all` skips a
route with a parameter unless a route you name is one of its pages. `--json` prints `{ok, shots, skipped, problems}` on
one line.

### Clicking before the picture: `--step`

```sh
vp run shot /settlements/new --step 'type:Amount=1,000,000' --step 'click:Save' --step 'wait:Saved'
vp run shot /positions --step 'click:Book' --step 'click:Rates' --step 'press:Escape'
vp run shot /import --step 'upload:CSV or Excel file=tests/trades.csv' --step 'wait:Import 2 rows'
vp run shot /risk --step 'dblclick:css=[role=grid]@180,52'      # drills the pivot's cell at that point
```

| Step                 | Does                                                                   |
| -------------------- | ---------------------------------------------------------------------- |
| `click:TARGET`       | clicks it                                                              |
| `dblclick:TARGET`    | double-clicks it, as a grid's or a pivot's cell drills                 |
| `hover:TARGET`       | moves the pointer over it                                              |
| `type:TARGET=TEXT`   | fills it with TEXT; nothing after `=` clears it                        |
| `upload:FILE`        | chooses FILE, a path from the app's root, in the page's one file input |
| `upload:TARGET=FILE` | chooses FILE in the file input TARGET names, or the chooser it opens   |
| `press:KEY`          | presses a key or chord, as `Enter`, `Escape` or `Control+k`            |
| `wait:MS`            | waits that many milliseconds                                           |
| `wait:TARGET`        | waits until it shows                                                   |

A TARGET is a control's exact name, label or placeholder, as the `.aria.yml` shows it, or an element's exact text; or a
CSS selector when it starts with `#`, `.` or `[`, or after `css=`, as `css=main button`. It must pick one element that
shows. Steps act on one route, so give them with one route and no `--all`. `vp run docs NAME` lists, under "In a
test", the names a component gives its controls, such as FileImport's "CSV or Excel file" and "Import 2 rows".

- **A grid's or a pivot's cell** is drawn on a canvas, with no element of its own: end the target with `@X,Y`, a point
  in CSS pixels from the grid's top left corner, read from the picture, as `dblclick:css=[role=grid]@180,52`. A click
  and a hover take a point too.
- **An upload** takes a file the app holds, under `tests/` or `fixtures/`: write the file first, then name the file
  input by its label, hidden or not, or the button that opens the browser's chooser. Do not drive Playwright by hand
  to upload a file.

### Comparing with a baseline: `--compare`

```sh
vp run shot --all --compare baselines   # each .shots/NAME.png against baselines/NAME.png
```

A picture that differs fails, giving the count of changed pixels and `.shots/NAME.diff.png`, the changes in red. Copy
a picture into the folder to make it the baseline. Pictures differ from one operating system to the next, so make and
compare baselines in WSL.

Take one shot of each page you changed, in both modes when you changed colours. `.shots/` is not committed.

## Clicking through: Playwright CLI

For more than `--step` does, which clicks, double-clicks, types and uploads, such as reading the page between actions or following a link and looking around, drive
the page with Playwright CLI in a session named after the app. It needs `vp dev` running: start it in the background,
read the URL from what it prints, and stop it with `vp run dev-stop` when you are done.

```sh
vp dev > .shots/dev.log 2>&1 &                               # .shots/dev.log says http://localhost:PORT
vp dlx @playwright/cli@0.1.23 install-browser chrome-for-testing   # once per machine
pw() { vp dlx @playwright/cli@0.1.23 -s=app "$@"; }
pw open --browser=chromium http://localhost:PORT/positions
pw snapshot                     # the page's tree, each element with a ref such as f1e7
pw find "Record a settlement"   # search the tree instead of reading it all
pw click f1e7                   # act on a ref from the latest snapshot
pw fill f1e12 "1mm" --submit
pw console error                # errors since the page opened
pw screenshot                   # when you need to see it
pw close
vp run dev-stop                 # stops the vp dev this app recorded, by its process id
```

`vp dev` records its process and port in `node_modules/.cache/basis-ui/dev-server.json`, and `vp run dev-stop` stops
exactly that process, or says that none is running. Never stop a server by matching its name, as `pkill -f "vp dev"`
or `killall node`: the pattern matches your own shell, which ends the command, and on a shared machine every other
developer's server.

- Take a new snapshot after every action that changes the page: refs belong to the snapshot they came from.
- Prefer `find` and `snapshot` to screenshots: they are text, and cheaper to read.
- `set-color-scheme dark` and `resize 390 844` show the other mode and a narrow screen.
- Files it writes go to `.playwright-cli/`; delete the folder when you are done.

## What to check

- The page draws what the fixtures hold, with nothing cut off or overlapping.
- No console errors, no axe violations, and every request to `/api` answered by what you meant.
- Every control has a name in the accessibility tree, and headings are in order.
- Both modes, when you changed colours or added a component.
