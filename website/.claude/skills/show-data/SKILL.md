---
metadata:
  basis-ui: "managed by basis-ui: `vp run sync` rewrites it"
name: show-data
description: "Show a large table, a pivot or a chart with @basis/ui/analytics: the grid for thousands to a million rows, the pivot for grouped totals, and every chart kind. Use when a page holds more rows than DataTable's cap, needs grouping, totals or a pivot, or draws a chart."
---

# Showing data with parallax

`@basis/ui/analytics` draws grids, pivots and charts on a canvas from an engine in a Web Worker, so a million rows scroll,
sort and filter at once. `DataTable` is for a few hundred rows whose cells hold links and buttons; past its cap of
2,000, or for grouping, use the grid. `vp run docs Grid`, `vp run docs Pivot`, `vp run docs Chart` and `vp run docs
LayoutInput` print each one's props and fields.

Keep the provider inside a lazy route. After the first analytics import, run `vp run sync` to include the
stylesheet and give each route that starts the engine a `wasm` budget in gzipped kB. Use `defaultLayout`
when the grid owns edits. Supply `layout` and `onLayoutChange` together to control the whole view. Pass
filter-bar constraints as `externalFilters` so user filters, widths and search survive a URL change.

```tsx
import { Grid, ParallaxProvider, useDataset } from "@basis/ui/analytics";
import type { LayoutFor } from "@basis/ui/analytics";
import { arrowResponse } from "@basis/ui";
import { useState } from "react";

// Once, around the pages that use it: it starts the engine's worker.
<ParallaxProvider prewarm>{children}</ParallaxProvider>;

// In the page: the dataset, typed by its rows' type, streamed from an Arrow route whose URL the generated client gives.
// The signal cancels the request once nothing waits for it, as when the user leaves the page first.
const positions = useDataset<Position>(
  "positions",
  async ({ signal }) => arrowResponse(getPositionsUrl(), { signal }),
  { primaryKey: "position_id" },
);
// The layout is the page's state, typed by the rows, and the grid hands back each change the user makes.
const [layout, setLayout] = useState<LayoutFor<Position>>({
  sort: [{ column: "market_value_usd", descending: true }],
});
<Grid dataset={positions} layout={layout} onLayoutChange={setLayout} asOf="2026-11-06" />;
```

- **The name** is the page's key for the rows: components that give one name the same source share one load, and two
  that give it different data both fail, saying so. A dataset that takes a parameter puts it in the name,
  ``useDataset(`positions-${fund}`, …)``, so that each fund's rows are their own.
- **The layout** is the view: columns, sorts, filters, groups, pivots, formats, widths, pinned columns, `titles` and
  totals. Its column names are the row type's, so a typo is a type error. It is plain JSON: keep it in state, the
  address, or a `SavedViews` store. `onLayoutChange` gives back a whole `Layout` that names only the rows' columns,
  `ChangedLayout<Position>`, which the setter of a `useState<LayoutFor<Position>>` takes, on `Grid`, `Pivot` and
  `Chart` alike.
- **Cells**: `cells` draws a column as a `bar`, `heat`, `badge`, `sparkline` or `link`, and `rules` formats cells by the
  filters' conditions. Exports write what Excel can express.
- **Events and menu**: `onCellClick`, `onRowActivate`, `onContextMenu`, and `contextMenuItems` for the app's own items
  in the right-click menu; the `ref`'s `scrollTo`, `getSelection`, `copy` and `export("xlsx" | "csv")`. Give the grid
  a `rowKey`, such as `trade_id`, and name a record by the event's `key`: its `row` is the view row, which the next
  sort or filter gives another record, so `rows[event.row]` opens the wrong one.
- **Pivot**: `<Pivot>` groups rows and columns with measures. A grouped pivot opens collapsed, its first level of
  groups shown, unless the layout sets `expand_depth`, the levels it opens: one row grouping shows every group either
  way, and `expand_depth: 2` opens two. A double click on a value, or Enter on the focused one, shows the rows behind
  it below the pivot; `drillLayout(layout, path)` gives that view from the `LayoutFor<Position>` the page holds. Give
  each pivot a `label`, which names its table and its settings (`Exposure settings`), so two on a page differ.
- **Charts**: `<Chart>` takes the same dataset and a layout whose `chart` section says what to draw: line, area, bar,
  scatter, heatmap, histogram, candlestick, OHLC, pie, donut or waterfall, with indicators and panes. It takes its
  parent's height, so give the parent one, such as a card's `h-80`; a tile-sized chart names its marks in a legend.
- **As of**: pass `asOf`, the date the data is for, so the status bar never shows the browser's load time.
- **A page test** answers the dataset's route with its committed fixture, `fixtureBody` and the generated handler,
  and reads a figure from the focused cell, which the grid says as text since its canvas has none. A grid draws only
  in Chromium, so name the file `*.browser.test.ts`, as `src/pages/positions.browser.test.ts`: it holds no JSX. For a
  page whose layout groups by `desk` with a sum of `market_value`, titled `Market value`, over a fixture whose Credit
  positions sum to 202.25:

  ```ts
  import { fixtureBody, mockApi, renderApp, screen, userEvent, waitFor } from "@basis/ui/testing";
  import { expect, test } from "vite-plus/test";

  import { getPositionsMockHandler } from "#api/mocks.ts";
  import { routeTree } from "#routes.ts";

  await mockApi(getPositionsMockHandler(await fixtureBody("positions.json")));

  test("the positions page totals each desk's market value", async () => {
    renderApp(routeTree, "/positions");
    const grid = await screen.findByRole("grid", { name: "Positions" });
    // The total's row, then Credit's and Rates'.
    await waitFor(() => {
      expect(grid.getAttribute("aria-rowcount")).toBe("3");
    });
    grid.focus();
    // The first key selects the total's group cell; down to Credit's, then right to its market value.
    await userEvent.keyboard("{ArrowDown}{ArrowDown}{ArrowRight}");
    await waitFor(() => {
      expect(screen.getByRole("gridcell").textContent).toBe("Market value: 202.25");
    });
  });
  ```

The canvases follow the user's theme, mode and density from `@basis/ui`. Look at the page with `vp run shot` after
the first rows load (`--wait 2000`), and run `vp run verify`.
