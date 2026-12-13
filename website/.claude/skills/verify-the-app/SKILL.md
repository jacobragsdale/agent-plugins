---
metadata:
  basis-ui: "managed by basis-ui: `vp run sync` rewrites it"
name: verify-the-app
description: "Check that this app is right before saying a change is done: run every check in one command, read its ERROR lines, and fix each. Use after any change to the app, before committing, and when a commit or push hook fails."
---

# Verifying the app

```sh
vp run verify                          # formats the app, then every stage, then one summary
vp run verify --stage lint --stage types   # only the stages that failed
vp run verify --json                   # {ok, stages: [{name, ok, ms, errors: [{file, line, rule, message, fix}]}]}
```

`vp run verify` is the one command: it formats each file `vp fmt` would rewrite before it checks them, and says so in
one line, `Formatted 2 files: src/pages/bond.tsx and src/routes.ts.`, so run no `vp check --fix` before it. In CI, and
in the commit and push hooks, which run it with `--no-format`, it writes nothing, and a file not formatted fails its
lint stage: there `vp check --fix` formats it.

The stages run in order, each to its end: `sync` (the framework's files), `client` (the generated client against
`openapi.json`), `fixtures`, `config`, `lint`, `types`, `tests`, `build`, `budget` (each route's kilobytes) and
`suppressions`. The commit hook runs the fast ones; the push hook runs them all.

Every failure is one line that starts with `ERROR`, names the file and line, gives the reason and ends with its fix.
Do what the line says, then run the stages that failed again. Do not:

- turn a check off with a comment: `basis/no-suppressions` refuses it, and the stage counts them;
- restyle a component through `className`, or declare a colour or class in `src/styles.css`: the line names the
  variant, size or token to use, and `vp run docs NAME` shows them;
- raise a route's budget to pass `budget` without asking whether the page needs all it loads: its `ERROR` line names
  the route's largest scripts and what grew since it last passed. A lazy import is the first fix, and when the entry,
  which every route loads, grew, a value import in `src/routes.ts`, or in a module it imports, is the cause.

When the `tests` stage fails on a query that finds nothing, look the name up rather than in the package's built files:
`vp run docs NAME` lists, under "In a test", the roles and names of the controls a component renders, such as a
DataTable's `checkbox "Select {rowLabel}"` and `button "Actions for {rowLabel}"`; `vp run docs ApiError` the fields a
failed call's error has; and `vp run docs testing` every helper of `@basis/ui/testing`, each with an example. What a
page should show of a fixture, a column's total by a group, is `vp run fixtures show positions.json --sum
market_value --by desk`: never decode a fixture with a script of your own.

`budget` weighs each route as a signed-in user opens it, with its data from `fixtures/`, and every route of the router:
one with no budget of its own is held to the largest the app gives, and when it needs more the line names what to add.

Then look at what changed: `vp run shot /ROUTE` starts its own `vp dev`, writes the picture, the accessibility tree,
the console, the network and axe's report to `.shots/`, and stops the server (the `drive-the-app` skill); never start
`vp dev` for it. A change is done when `vp run verify` passes and the shot shows the page as asked.
