// Every page and every control of the portal, used the way a person would. Run with python3 -m evals portal.
import assert from "node:assert/strict";
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { after, before, describe, test } from "node:test";
import { setTimeout as pause } from "node:timers/promises";
import {
  count,
  helper,
  lab,
  picture,
  screen,
  server,
  start,
  stop,
  unused,
  visit,
} from "./browser.mjs";

before(start);
after(stop);

const SQL = "official/sql-migration-review";
const button = (scope, name) =>
  scope.getByRole("button", { name, exact: typeof name === "string" });
// Tabs keep their fields in the page after you leave them.
const field = (scope, name) =>
  scope.getByLabel(name, { exact: typeof name === "string" }).filter({ visible: true });
const link = (scope, name) => scope.getByRole("link", { name, exact: typeof name === "string" });
const text = (scope, words) =>
  scope.getByText(words, { exact: typeof words === "string" }).filter({ visible: true });
/** Looks without waitFor, which would first close the notification that may hold these words. */
async function says(scope, words) {
  const shown = text(scope, words).first();
  for (const end = Date.now() + 8000; !(await shown.isVisible()); await pause(50))
    assert.ok(Date.now() < end, `The page never said ${words}`);
}
const gone = (locator) => locator.first().waitFor({ state: "hidden" });
const dialog = (page) => page.getByRole("dialog");
const row = (page, text) => page.getByRole("row").filter({ hasText: text });
const address = (page) => new URL(page.url()).pathname + new URL(page.url()).search;

/** One person doing one thing. A failure leaves a picture of the page as it was. */
function journey(name, user, path, run) {
  test(name, { timeout: 120000 }, async () => {
    const page = await visit(user, path);
    try {
      await run(page);
      assert.deepEqual(page.problems, [], "The page logged errors");
    } catch (error) {
      await picture(page, `FAILED ${name}`);
      if (page.problems.length) console.log(`${name}, logged by the page:`, page.problems);
      throw error;
    } finally {
      await page.context().close();
    }
  });
}

/** Waits until the server agrees. */
async function until(read, accept, what) {
  let value;
  for (let tries = 0; tries < 60; tries++) {
    value = await read();
    if (accept(value)) return value;
    await pause(150);
  }
  assert.fail(`${what}: ${JSON.stringify(value)?.slice(0, 300)}`);
}

/** Uses a copy button, and waits for its text. The browser has one clipboard, so tests take turns with it. */
let clipboard = Promise.resolve();
async function copies(control, expected) {
  const page = control.page();
  await control.waitFor({ timeout: 25000 });
  const turn = clipboard.then(async () => {
    await page.evaluate(() => navigator.clipboard.writeText(""));
    await control.click();
    await until(
      () => page.evaluate(() => navigator.clipboard.readText()),
      (words) => (expected instanceof RegExp ? expected.test(words) : words === expected),
      "Copied",
    );
  });
  clipboard = turn.catch(() => {});
  await turn;
}

/** Switches tabs. Both panels count as visible for a moment. */
async function open(page, name) {
  await page.getByRole("tab", { name }).click();
  await page.waitForFunction(
    () =>
      [...document.querySelectorAll("[role=tabpanel]")].filter((el) => el.checkVisibility())
        .length === 1,
  );
}

/** Clicks something that asks first: says no, checks nothing happened, then says yes. */
async function confirmed(page, locator, question, stillThere) {
  page.answer = false;
  await locator.click();
  assert.match(page.questions.at(-1) ?? "", question);
  await stillThere();
  page.answer = true;
  await locator.click();
}

/** Writes a skill folder to choose in the browser's file window. */
function skill(id, files = {}) {
  const folder = join(lab.out, "files", id);
  const all = {
    "SKILL.md": `---\nname: ${id}\ndescription: Look up build log codes for the ${id} tests.\n---\n\n# Log codes\n\nReport the code.\n`,
    ...files,
  };
  for (const [path, text] of Object.entries(all)) {
    mkdirSync(dirname(join(folder, path)), { recursive: true });
    writeFileSync(join(folder, path), text);
  }
  return folder;
}
async function choose(page, name, path) {
  const [chooser] = await Promise.all([
    page.waitForEvent("filechooser"),
    button(page, name).click(),
  ]);
  await chooser.setFiles(path);
}
/** Fills in what people search by. */
async function describePlugin(page, summary) {
  await field(page, "Summary").fill(summary);
  await field(page, "Category").selectOption("operations");
  await field(page, "Capabilities (comma-separated)").fill("Find stuck jobs, find-owner");
  await field(page, "Systems it uses (comma-separated)").fill("job-queue");
  await field(page, "Roles it’s for (comma-separated)").fill("support-analyst");
  await field(page, "Reads data").check();
}
/** Publishes a skill through the page, for the tests that need one of their own. */
async function publish(page, team, id, { version, visibility } = {}) {
  await page.goto(lab.url + "/publish");
  await open(page, "Upload files");
  await choose(page, "Choose folder", skill(id));
  await field(page, "Publish as").selectOption(team);
  if (visibility) await field(page, "Who can use it?").selectOption(visibility);
  if (version) {
    await text(page, "Name, tags and version (optional)").click();
    await field(page, "Version").fill(version);
  }
  await button(page, "Publish plugin").click();
  await page.waitForURL(`**/p/${team}/${id}`);
}

describe("every page", { concurrency: 4 }, () => {
  const pages = {
    home: "/",
    explore: "/explore",
    skills: "/skills",
    mcp: "/mcp",
    search: "/explore?q=sql",
    "no results": "/explore?q=zzzz",
    skill: "/p/" + SQL,
    "mcp server": "/p/official/jira-remote",
    bundle: "/bundles/data-team/starter-kit",
    setup: "/installed",
    publish: "/publish",
    teams: "/teams",
    team: "/teams/data-team",
    "restricted server": "/p/data-team/warehouse-mcp",
    admin: "/admin",
    "missing plugin": "/p/official/missing",
    "missing bundle": "/bundles/official/missing",
    "missing team": "/teams/missing",
    "missing page": "/nowhere",
  };
  // An admin whose computer has the old app, a team member who is set up, and someone who just arrived.
  for (const user of ["developer", "installer", "visitor"])
    for (const [name, path] of Object.entries(pages))
      journey(`${name} as ${user}`, user, path, async (page) => {
        // Some of these pages are missing, or not for everyone. They must say so, not break.
        const allow = /^HTTP (403|404) GET \/api/;
        await screen(page, `${name} as ${user}`, { allow });
        await page.emulateMedia({ colorScheme: "dark" });
        await screen(page, `${name} as ${user}, dark`, { allow });
        await page.emulateMedia({ colorScheme: "light" });
        await page.setViewportSize({ width: 960, height: 900 });
        await screen(page, `${name} as ${user}, narrow`, { allow });
      });

  journey("every link leads somewhere", "developer", "/", async (page) => {
    const queue = [
      "/",
      "/explore",
      "/teams/data-team",
      "/publish",
      "/admin",
      "/p/data-team/warehouse-mcp",
    ];
    const visited = new Set();
    while (queue.length) {
      const path = queue.shift();
      if (visited.has(path)) continue;
      visited.add(path);
      await page.goto(lab.url + path);
      await page.locator("main h1").first().waitFor();
      await page.waitForLoadState("networkidle").catch(() => {});
      assert.doesNotMatch(
        await page.locator("main").innerText(),
        /(Package|Bundle|Team) unavailable|not found|doesn’t exist/i,
        `${path} leads nowhere`,
      );
      for (const href of await page
        .locator("a[href]")
        .evaluateAll((links) => links.map((a) => a.href))) {
        const url = new URL(href);
        if (url.origin === lab.url && !/^\/(downloads|api)\//.test(url.pathname))
          queue.push(url.pathname + url.search);
        else if (url.origin !== lab.url)
          assert.match(url.protocol, /^(https|agent-plugins):$/, href);
      }
    }
    assert.ok(visited.size > 15, `Only ${visited.size} pages are linked`);
  });
});

// These pages show nothing but the error, and the browser's own reload is the way back.
const NO_RETRY = ["/p/" + SQL, "/bundles/data-team/starter-kit", "/teams/data-team"];

describe("when the server fails", { concurrency: 4 }, () => {
  for (const path of [
    "/",
    "/explore",
    "/explore?q=sql",
    "/p/" + SQL,
    "/bundles/data-team/starter-kit",
    "/installed",
    "/teams",
    "/teams/data-team",
    "/publish",
    "/admin",
  ])
    journey(
      `${path} says so and recovers`,
      path === "/admin" ? "developer" : "installer",
      "/nowhere",
      async (page) => {
        let failing = true;
        await page.route("**/api/v2/**", (route) =>
          failing && route.request().method() === "GET"
            ? route.fulfill({
                status: 503,
                contentType: "application/json",
                body: '{"title":"Try again later."}',
              })
            : route.fallback(),
        );
        await page.goto(lab.url + path);
        await page.getByRole("alert").first().waitFor({ timeout: 20000 });
        await screen(page, `${path} while the server fails`, { allow: /^HTTP (503|404)/ });
        failing = false;
        const alerts = page.getByRole("alert");
        const retry = page.locator("main").getByRole("button", { name: /^(Try again|Refresh)$/ });
        for (let tries = 0; tries < 6 && (await alerts.count()) && (await retry.count()); tries++) {
          await retry.first().click();
          await page.waitForTimeout(500);
        }
        if (await alerts.count()) {
          assert.ok(NO_RETRY.includes(path), `${path} has no button that recovers`);
          await page.reload();
        }
        await gone(alerts);
        await screen(page, `${path} after the server is back`, { allow: /^HTTP (503|404)/ });
      },
    );
});

// These count and search the whole catalog, so they come before the tasks that change it.
describe("looking around", { concurrency: 4 }, () => {
  journey("find a plugin", "reader", "/", async (page) => {
    await button(page, "How it works").click();
    await says(dialog(page), "How plugins work");
    await screen(page, "how it works");
    await button(dialog(page), "Close").click();
    await gone(dialog(page));

    await page.keyboard.press("/");
    await page.keyboard.type("sql");
    await link(page, "SQL Migration Review").waitFor();
    assert.match(address(page), /q=sql/);
    await button(page, "Clear search").click();
    assert.equal(await field(page, "Search plugins").inputValue(), "");
    await page.keyboard.type("notes");
    await link(page, "Meeting Notes & Action Items").waitFor();
    await page.keyboard.press("Escape");
    assert.equal(await field(page, "Search plugins").inputValue(), "");

    await page.goto(lab.url + "/explore");
    const titles = () => page.locator("article h3").allInnerTexts();
    await until(titles, (t) => t.length > 4, "The catalog is short");
    const everything = (await titles()).length;
    for (const [name, tier] of [
      ["Official", "official"],
      ["Team", "team"],
      ["Community", "community"],
    ]) {
      await button(page.getByRole("group", { name: "Quality tier" }), name).click();
      await page.waitForURL(`**tier=${tier}`);
      const some = (await titles()).length;
      assert.ok(some > 0 && some < everything, `${name} shows ${some} of ${everything}`);
    }
    await button(page.getByRole("group", { name: "Quality tier" }), "All").click();
    await until(titles, (t) => t.length === everything, "All tiers");

    await button(page, "Filters").click();
    const filters = dialog(page);
    await field(filters, /^\s*Quality/).selectOption("official");
    await field(filters, /^\s*Published by/).selectOption("data-team");
    await says(page, "No plugins match these filters.");
    await screen(page, "filters");
    await button(filters, "Clear filters").click();
    await until(titles, (t) => t.length === everything, "Cleared filters");
    await field(filters, "Restricted").check();
    await page.waitForURL("**restricted=true");
    assert.ok(
      (await titles()).includes("Analytics Warehouse MCP") &&
        !(await titles()).includes("SQL Migration Review"),
    );
    await field(filters, "Installed").check();
    await page.keyboard.press("Escape");
    await button(page, "Remove Restricted filter").click();
    await button(page, "Remove Installed filter").click();
    await until(titles, (t) => t.length === everything, "Removed filters");

    await field(page, "Sort by").selectOption("name");
    const sorted = await until(titles, (t) => t[0]?.startsWith("Analytics"), "Sorted by name");
    assert.deepEqual(
      sorted,
      [...sorted].sort((a, b) => a.localeCompare(b)),
    );
    await link(page.getByRole("navigation", { name: "Plugin type" }), /^MCP servers/).click();
    await page.waitForURL("**/mcp**");
    assert.ok(!(await titles()).includes("SQL Migration Review"));
    await screen(page, "sorted MCP servers");
  });

  journey("hide a suggestion and bring it back", "visitor", "/explore?q=notes", async (page) => {
    await button(page, /^Hide Meeting Notes/).click();
    await says(page, /^Hidden Meeting Notes/);
    await until(
      () => server("visitor", "preferences"),
      (p) => p.exclusions.includes("developer/meeting-notes"),
      "Not hidden",
    );
    await page.goto(lab.url + "/installed");
    await says(page, "Hidden plugins (1)");
    await screen(page, "a hidden plugin");
    await button(page, "Restore").click();
    await says(page, /^Restored Meeting Notes/);
    assert.deepEqual((await server("visitor", "preferences")).exclusions, []);
  });

  journey("jump with quick search", "reader", "/teams", async (page) => {
    await button(page, "Quick search").click();
    await dialog(page)
      .getByRole("combobox")
      .or(dialog(page).getByRole("textbox"))
      .first()
      .fill("sql");
    await page.getByRole("option", { name: "SQL Migration Review" }).waitFor();
    await screen(page, "quick search");
    await page.keyboard.press("Enter");
    await page.waitForURL("**/p/" + SQL);
    await page.keyboard.press("Control+k");
    await dialog(page).waitFor();
    await page.keyboard.press("Escape");
    await gone(dialog(page));
  });

  journey("change how the portal looks", "reader", "/explore", async (page) => {
    const look = () =>
      page.evaluate(() => {
        const { classList, dataset, style } = document.documentElement;
        const { density, motion } = dataset;
        return JSON.stringify([
          [...classList].sort(),
          density,
          motion,
          style.colorScheme,
          getComputedStyle(document.body).backgroundColor,
        ]);
      });
    const pick = async (name) => {
      await button(page, "reader").click();
      await page.getByRole("menuitemradio", { name, exact: true }).click();
      await page.keyboard.press("Escape");
      await gone(page.getByRole("menu"));
      return look();
    };
    const light = await pick("Light");
    const dark = await pick("Dark");
    assert.notEqual(light, dark);
    await page.reload();
    await page.locator("article").first().waitFor();
    assert.equal(await look(), dark, "The choice is lost after a reload");
    assert.equal(await pick("System"), light, "This computer is set to light");
    assert.notEqual(await pick("Compact"), await pick("Comfortable"));
    assert.notEqual(await pick("Reduced"), await pick("Full"));
    await button(page, "reader").click();
    await page.getByRole("menuitemradio", { name: "Dark" }).waitFor();
    await screen(page, "account menu");
  });
});

describe("tasks", { concurrency: 4 }, () => {
  journey("publish and look after a skill", "developer", "/publish", async (page) => {
    await text(page, "Prefer a standalone prompt instead of /publish?").click();
    await copies(button(page, "Copy standalone prompt"), /.{100}/s);

    await open(page, "Upload files");
    const wrong = join(skill("wrong"), "notes.md");
    writeFileSync(wrong, "# Notes\n");
    await choose(page, "Choose file", wrong);
    await says(page, /^Choose a folder containing SKILL.md/);
    await screen(page, "the wrong file");
    const files = {
      "scripts/check.py": "print('ok')\n",
      "assets/data.bin": Buffer.from([0, 159, 146, 150, 0, 255]),
    };
    await choose(page, "Choose folder", skill("log-codes", files));
    await says(page, "3 files selected");
    await button(page, "Clear").click();
    assert.ok(await button(page, "Publish plugin").isDisabled());
    await choose(page, "Choose folder", skill("log-codes", files));
    assert.equal(await field(page, "Plugin ID").inputValue(), "log-codes");
    await field(page, "Plugin ID").fill("build-log-codes");
    await field(page, "Publish as").selectOption("data-team");
    await field(page, "Who can use it?").selectOption("private");
    await field(page, /groups/i).fill("SG-Build, SG-Release");
    await field(page, /^Release notes/).fill("First version");
    await text(page, "Name, tags and version (optional)").click();
    await field(page, "Display name").fill("Build Log Codes");
    await field(page, "Short description").fill("Look up build log codes.");
    await field(page, "Tags (comma-separated)").fill("builds, logs");
    await field(page, "Version").fill("1.0.0");
    await screen(page, "a skill ready to publish");
    await button(page, "Publish plugin").click();
    await page.waitForURL("**/p/data-team/build-log-codes");
    await says(page, "Published data-team/build-log-codes 1.0.0");
    const path = "packages/data-team/build-log-codes";
    const made = await server("developer", path);
    assert.deepEqual(
      [made.name, made.version, made.tags],
      ["Build Log Codes", "1.0.0", ["builds", "logs"]],
    );
    assert.deepEqual((await server("developer", "access/data-team/build-log-codes")).groups, [
      "SG-Build",
      "SG-Release",
    ]);
    assert.equal(
      (await server("newcomer", path)).status,
      404,
      "Someone outside the groups can see it",
    );

    await text(page, /^Preview files/).click();
    await says(page, "Report the code.");
    await copies(button(page, "Copy file content"), /^---\nname/);
    await button(page, /^check\.py/).click();
    await page.locator("[data-slot=code-editor]").getByText("print").first().waitFor();
    await screen(page, "a script");
    await button(page, "scripts/").click();
    await gone(button(page, /^check\.py/));
    await button(page, /^data\.bin/).click();
    const [download] = await Promise.all([
      page.waitForEvent("download"),
      button(page, /Download/).click(),
    ]);
    assert.equal(download.suggestedFilename(), "data.bin");

    await text(page, "About this plugin").click();
    await copies(
      button(page, "Copy /publish update data-team/build-log-codes"),
      "/publish update data-team/build-log-codes",
    );
    await button(page, "Edit").click();
    await button(page, "Remove SG-Release").click();
    await field(page, "AD / Entra Security Groups").fill("SG-Reports");
    await button(
      page
        .locator("div")
        .filter({ has: page.locator("#rbac-group") })
        .last(),
      "Add",
    ).click();
    await field(page, "Allowed Team Namespaces").fill("research");
    await button(
      page
        .locator("div")
        .filter({ has: page.locator("#rbac-team") })
        .last(),
      "Add",
    ).click();
    await screen(page, "editing access");
    await button(page, "Save Access").click();
    await says(page, /^Saved restricted access/);
    const access = await server("developer", "access/data-team/build-log-codes");
    assert.deepEqual(
      [access.groups, access.teams.map((t) => t.namespace)],
      [["SG-Build", "SG-Reports"], ["research"]],
    );
    await button(page, "Edit").click();
    await button(page, "Remove research").click();
    await field(page, "Visibility").selectOption("public");
    await button(page, "Cancel").click();
    assert.equal(
      (await server("developer", "access/data-team/build-log-codes")).visibility,
      "private",
      "Cancel saved it",
    );

    await text(page, "Version history").click();
    await button(page, "v1.0.0").click();
    const history = row(page, "v1.0.0");
    await confirmed(page, button(history, "Withdraw"), /^Withdraw v1\.0\.0/, () =>
      button(history, "Withdraw").waitFor(),
    );
    await says(page, "Withdrew v1.0.0.");
    assert.ok((await server("developer", path)).versions[0].yanked);
    await button(history, "Restore").click();
    await says(page, "Restored v1.0.0.");
    await confirmed(page, button(page, "Revoke Package"), /^Revoke Build Log Codes/, () =>
      button(page, "Revoke Package").waitFor(),
    );
    await says(page, "Package revoked.");
    await screen(page, "a revoked plugin");
    assert.ok((await server("developer", path)).revoked);
    await button(page, "Restore Package").click();
    await says(page, "Package restored.");
    assert.ok(!(await server("developer", path)).revoked);
    await confirmed(page, button(page, "Delete Package"), /^Permanently delete/, () =>
      button(page, "Delete Package").waitFor(),
    );
    await says(page, "Deleted data-team/build-log-codes.");
    assert.equal(address(page), "/");
    assert.equal((await server("developer", path)).status, 404);
  });

  journey("publish an MCP server and review it", "installer", "/publish", async (page) => {
    await copies(button(page, "Copy /publish"), "/publish");
    await open(page, "Connect MCP server");
    await open(page, "Ask OpenCode");
    await open(page, "Connect MCP server");
    await field(page, "MCP endpoint").fill("https://user:pass@127.0.0.1/tools");
    await field(page, "Plugin ID").fill("queue");
    await button(page, "Publish MCP server").click();
    await says(page, "Use an HTTPS endpoint without credentials.");
    const send = async (version) => {
      await field(page, "MCP endpoint").fill("https://queue.contoso.test/mcp");
      await field(page, "Authentication").selectOption("key");
      await field(page, "Variable name").fill("QUEUE_TOKEN");
      await field(page, "Prompt for users").fill("Queue token");
      await field(page, "Link to get a key (optional)").fill("https://queue.contoso.test/tokens");
      await field(page, "Plugin ID").fill("queue");
      await field(page, "Who can use it?").selectOption("public");
      await field(page, /^Release notes/).fill("Reads queues");
      await text(page, "Name, tags and version (optional)").click();
      await field(page, "Display name").fill("Contoso Queue");
      await field(page, "Short description").fill("Read how many jobs are stuck.");
      await field(page, "Tags (comma-separated)").fill("queues");
      await field(page, "Version").fill(version);
      await text(page, "Search details (optional)").click();
      if (version === "1.0.0") {
        await field(page, "Summary").fill("Read how many jobs are stuck, by queue.");
        await button(page, "Publish MCP server").click();
        await says(page, /^Search details still need a category, a capability, a system, a role/);
        await screen(page, "unfinished search details");
      }
      await describePlugin(page, "Read how many jobs are stuck, by queue.");
      if (version === "1.0.0") await screen(page, "an MCP server ready to publish");
      await button(page, "Publish MCP server").click();
      await says(page, `Submitted for review installer/queue ${version}`);
      await page.waitForURL("**/p/installer/queue");
    };
    await send("1.0.0");
    await screen(page, "a server waiting for review");
    await text(page, "Preview server settings").click();
    await copies(button(page, "Copy mcp.json"), /QUEUE_TOKEN/);

    const admin = await visit("developer", "/admin");
    await open(admin, /^Reviews/);
    const card = admin.locator("[data-slot=card]").filter({ hasText: "installer/queue" });
    await button(card, "Reject v1.0.0").click();
    await says(admin, /^Explain why you’re rejecting/);
    await screen(admin, "a review");
    await field(card, "Review note for installer/queue").fill("Say which queues it reads.");
    await button(card, "Reject v1.0.0").click();
    await says(admin, "Rejected installer/queue v1.0.0.");
    await gone(card);
    await page.goto(lab.url + "/publish");
    await open(page, "Connect MCP server");
    await send("1.0.1");
    await admin.reload();
    await open(admin, /^Reviews/);
    await button(card, "Approve v1.0.1").click();
    await says(admin, "Approved installer/queue v1.0.1.");
    const live = await server("newcomer", "packages/installer/queue");
    assert.equal(live.version, "1.0.1");
    assert.equal(live.listing.summary, "Read how many jobs are stuck, by queue.");
    assert.deepEqual(live.listing.capabilities, ["find-stuck-jobs", "find-owner"]);
    await admin.context().close();
  });

  journey("share a plugin of your own", "reader", "/publish", async (page) => {
    await publish(page, "reader", "own-codes", { visibility: "private" });
    await says(page, "To help people find it, publish it again with search details.");
    assert.equal(await text(page, /discovery\.yaml/).count(), 0);

    await page.goto(lab.url + "/publish");
    await open(page, "Upload files");
    await choose(page, "Choose folder", skill("own-codes"));
    await field(page, "Who can use it?").selectOption("private");
    await field(page, /^Additional security groups/).fill("SG-Build");
    await field(page, "Summary").waitFor();
    await text(page, "Search details (needed to share with groups)").click();
    await gone(field(page, "Summary"));
    await button(page, "Publish new version").click();
    await says(page, /^Search details still need a summary/);
    await describePlugin(page, "Look up what a build log code means.");
    await screen(page, "sharing a plugin of your own");
    await button(page, "Publish new version").click();
    await page.waitForURL("**/p/reader/own-codes");
    const mine = await server("reader", "packages/reader/own-codes");
    assert.equal(mine.listing.summary, "Look up what a build log code means.");
    assert.deepEqual((await server("reader", "access/reader/own-codes")).groups, ["SG-Build"]);

    // The form starts from what is there, and leaves a folder with its own listing alone.
    await page.goto(lab.url + "/publish");
    await open(page, "Upload files");
    await choose(page, "Choose folder", skill("own-codes"));
    await text(page, "Search details (optional)").click();
    await until(
      () => field(page, "Summary").inputValue(),
      (summary) => summary === mine.listing.summary,
      "Not filled in",
    );
    await field(page, "Summary").fill("These words belong to this plugin.");
    await choose(page, "Choose folder", skill("own-codes", { "discovery.yaml": "version: 1\n" }));
    await gone(text(page, "Search details (optional)"));

    // One MCP file can hold several servers.
    const servers = Object.fromEntries(
      ["one", "two"].map((id) => [
        id,
        { type: "streamable-http", url: `https://${id}.contoso.test/mcp` },
      ]),
    );
    const file = join(skill("servers"), "tools.json");
    writeFileSync(
      file,
      JSON.stringify({
        $schema: "https://agent-plugins.org/schemas/1.0.0/mcp.schema.json",
        mcpServers: servers,
      }),
    );
    await choose(page, "Choose file", file);
    assert.equal(await field(page, "Summary").inputValue(), "");
    await describePlugin(page, "Read two queues.");
    await field(page, "Not sure").check();
    await field(page, "Not sure").uncheck();
    await button(page, "Publish plugin").click();
    await page.waitForURL("**/p/reader/tools");
    const tools = await server("reader", "packages/reader/tools");
    assert.equal(tools.listing.summary, "Read two queues.");
  });

  journey("create and run a team", "developer", "/teams", async (page) => {
    await button(page, "New team").click();
    await screen(page, "a new team");
    await button(page, "Cancel").click();
    await gone(dialog(page));
    await button(page, "New team").click();
    await field(page, "Team ID").fill("1");
    await button(page, "Create team").click();
    assert.equal(await field(page, "Team ID").evaluate((el) => el.validity.valid), false);
    await field(page, "Team ID").fill("build-tools");
    await field(page, "Display name (optional)").fill("Build Tools");
    await field(page, "Default package visibility").selectOption("private");
    await button(page, "Create team").click();
    await page.waitForURL("**/teams/build-tools");
    const team = () => server("developer", "teams/build-tools");
    assert.deepEqual(
      [(await team()).displayName, (await team()).visibility],
      ["Build Tools", "private"],
    );
    await field(page, "Default visibility").selectOption("public");
    await says(page, "Default team visibility set to public.");
    assert.equal((await team()).visibility, "public");

    await open(page, /^Groups/);
    await field(page, "AD / Entra Security Group").fill("SG-Build");
    await button(page, "Link group").click();
    await says(page, "Linked SG-Build as member in Build Tools.");
    await button(page, "Edit role for SG-Build").click();
    await field(page, "Role").selectOption("publisher");
    await button(page, "Update role").click();
    await says(page, "Updated SG-Build as publisher in Build Tools.");
    assert.equal((await team()).groups[0].role, "publisher");
    await confirmed(page, button(page, "Remove SG-Build"), /SG-Build/, () =>
      row(page, "SG-Build").waitFor(),
    );
    await gone(row(page, "SG-Build"));
    assert.deepEqual((await team()).groups, []);

    await open(page, /^Members/);
    await field(page, "Account").fill("reader");
    await field(page, "Role").selectOption("publisher");
    await button(page, "Add member").click();
    await says(page, "Added reader as publisher in Build Tools.");
    await button(page, "Edit role for reader").click();
    await field(page, "Role").selectOption("owner");
    await button(page, "Update role").click();
    await says(page, "Updated reader as owner in Build Tools.");
    assert.equal((await team()).members.find((m) => m.account === "reader").role, "owner");
    await screen(page, "team members");
    await confirmed(page, button(page, "Remove reader"), /reader/, () =>
      row(page, "reader").waitFor(),
    );
    await gone(row(page, "reader"));
    assert.equal((await team()).members.length, 1);

    const repository = "https://dev.contoso.internal/build/_git/plugins";
    await open(page, /^Git/);
    await field(page, "Repository URL").fill(repository);
    await field(page, "Protected ref").fill("main");
    await field(page, "Source root").fill("plugins");
    await field(page, "New items").selectOption("public");
    await button(page, "Register").click();
    await row(page, repository).waitFor();
    const [binding] = await server("developer", "teams/build-tools/bindings");
    assert.deepEqual(
      [binding.protectedRef, binding.sourceRoot, binding.defaultVisibility],
      ["main", "plugins", "public"],
    );
    await screen(page, "a team repository");

    await open(page, /^Tokens/);
    await field(page, "Token Name").fill("reports");
    await button(page, "Create read token").click();
    await text(page, /^Show ap_read_/).click();
    const token = field(page, "New API token");
    await token.click();
    assert.match(await token.inputValue(), /^ap_read_/);
    await copies(button(page, "Copy API token"), /^ap_read_/);
    await screen(page, "a new token");
    await button(page, "Done").click();
    await gone(token);
    await field(page, "Token Name").fill("pipeline");
    await field(page, "Scope").selectOption("publish");
    await field(page, /binding|repository/i).selectOption(String(binding.id));
    await button(page, "Create publish token").click();
    await button(page, "Copy API token").waitFor();
    assert.equal((await server("developer", "tokens?ns=build-tools")).length ?? 2, 2);
    for (const name of ["reports", "pipeline"]) {
      await confirmed(page, button(page, `Revoke ${name}`), new RegExp(name), () =>
        row(page, name).waitFor(),
      );
      await gone(button(page, `Revoke ${name}`));
    }
    await open(page, /^Git/);
    await confirmed(page, button(page, `Revoke ${repository}`), /Revoke|Stop|Remove/, () =>
      row(page, repository).waitFor(),
    );
    await gone(button(page, `Revoke ${repository}`));
  });

  journey("move a plugin to Git and back", "developer", "/teams/research", async (page) => {
    for (const root of ["one", "two"]) {
      await open(page, /^Git/);
      await field(page, "Repository URL").fill(
        "https://dev.contoso.internal/research/_git/plugins",
      );
      await field(page, "Protected ref").fill("main");
      await field(page, "Source root").fill(root);
      await button(page, "Register").click();
      await row(page, root).waitFor();
    }
    await publish(page, "research", "to-git");
    await text(page, "About this plugin").click();
    assert.ok(await button(page, "Move to Git").isDisabled(), "Nobody chose a repository yet");
    await field(page, "Repository").selectOption({ index: 2 });
    await confirmed(page, button(page, "Move to Git"), /^Move research\/to-git to Git/, () =>
      button(page, "Move to Git").waitFor(),
    );
    await says(page, /^Moved research\/to-git to Git/);
    await screen(page, "a plugin from Git");
    assert.ok((await server("developer", "packages/research/to-git")).managedByGit);
    await confirmed(page, button(page, "Detach from Git"), /^Detach research\/to-git/, () =>
      button(page, "Detach from Git").waitFor(),
    );
    await says(page, /^Detached research\/to-git/);
    assert.ok(!(await server("developer", "packages/research/to-git")).managedByGit);
  });

  journey("run the marketplace as an admin", "developer", "/publish", async (page) => {
    await publish(page, "developer", "promoted");
    await page.goto(lab.url + "/admin");
    for (const name of [/^Adoption/, /^Reviews/, /^Teams/, /^Taxonomy/, /^Plugins/]) {
      await open(page, name);
      await screen(page, `admin ${name.source.slice(1)}`);
    }
    await button(page, "Refresh").click();

    await field(page, "Filter catalog packages").fill("promoted");
    const plugin = row(page, "developer/promoted").first();
    await gone(row(page, SQL).filter({ has: page.getByRole("button") }));
    await button(plugin, "Promote to Official").click();
    await button(plugin, "Remove Official").waitFor();
    assert.equal(
      (await server("developer", "packages/developer/promoted")).qualityTier,
      "official",
    );
    await button(plugin, "Remove Official").click();
    await button(plugin, "Promote to Official").waitFor();
    await confirmed(page, button(plugin, "Revoke"), /^Revoke /, () =>
      button(plugin, "Revoke").waitFor(),
    );
    await button(plugin, "Restore").waitFor();
    assert.ok((await server("developer", "packages/developer/promoted")).revoked);
    await button(plugin, "Restore").click();
    await button(plugin, "Revoke").waitFor();
    await link(plugin, "Access").click();
    await says(page, "Who can use this plugin");

    await page.goto(lab.url + "/admin");
    await open(page, /^Teams/);
    const team = row(page, "Investment Research");
    await button(team, "Verify team").click();
    await button(team, "Revoke verification").waitFor();
    assert.ok((await server("developer", "teams/research")).verified);
    await confirmed(page, button(team, "Revoke verification"), /^Remove verification/, () =>
      button(team, "Revoke verification").waitFor(),
    );
    await button(team, "Verify team").waitFor();

    await open(page, /^Taxonomy/);
    const fill = async (values) => {
      for (const [name, value] of Object.entries(values)) await field(page, name).fill(value);
    };
    await fill({
      "System ID": "build-logs",
      "Display name": "Build Logs",
      "Aliases (comma-separated)": "ci-logs, logs",
      "Owning team": "operations",
    });
    await button(page, "Add system").click();
    await says(page, "Saved taxonomy system build-logs.");
    await fill({ "System ID": "build-logs", "Display name": "Again" });
    await button(page, "Add system").click();
    await says(page, /^This system already exists/);
    await button(page, "Edit Build Logs").click();
    await screen(page, "editing a system");
    await button(page, /^Cancel/).click();
    await button(page, "Edit Build Logs").click();
    await field(page, "Display name").fill("Build Log Store");
    await button(page, /^(Save|Update)/).click();
    await row(page, "Build Log Store").waitFor();
    const { systems } = await server("developer", "admin/taxonomy");
    assert.deepEqual(
      [systems[0].name ?? systems[0].displayName, systems[0].aliases],
      ["Build Log Store", ["ci-logs", "logs"]],
    );
    await confirmed(page, button(page, "Delete build-logs"), /^Delete Build Log Store/, () =>
      row(page, "build-logs").waitFor(),
    );
    await gone(row(page, "build-logs"));
  });

  journey("set up a new computer", "newcomer", "/p/" + SQL, async (page) => {
    let missing = true;
    await page.route("**/downloads/**", (route) =>
      route.request().method() === "HEAD" && !missing
        ? route.fulfill({ status: 200, contentType: "application/octet-stream" })
        : route.fallback(),
    );
    await button(page, "Install SQL Migration Review").click();
    await says(dialog(page), "The installer is unavailable right now.");
    await screen(page, "no installer yet");
    missing = false;
    await button(dialog(page), "Try again").click();
    const get = link(dialog(page), "Download Agent Plugins");
    await get.waitFor();
    assert.match(await get.getAttribute("href"), /^\/downloads\/.*\.exe/);
    await screen(page, "ready to download");
    await get.evaluate((a) => a.addEventListener("click", (event) => event.preventDefault()));
    await get.click();
    await says(dialog(page), "Waiting for Agent Plugins to connect…");
    await link(dialog(page), "Download again").waitFor();

    // The page notices by itself when the helper reports in.
    const [done] = await Promise.all([
      helper("newcomer", "setup", "--non-interactive", "--apps", "opencode"),
      button(dialog(page), "Review & install SQL Migration Review").waitFor({ timeout: 25000 }),
    ]);
    assert.ok(done.ok);
    await button(dialog(page), "Review & install SQL Migration Review").click();
    await says(dialog(page), "Install SQL Migration Review?");
    await button(dialog(page), "Install for OpenCode").click();
    await button(dialog(page), "Done").click({ timeout: 25000 });
    await button(page, "Uninstall SQL Migration Review").waitFor({ timeout: 25000 });
    const { devices } = await server("newcomer", "me");
    assert.deepEqual(devices[0].installed, [SQL]);
  });

  /** Reads what the helper sent back, agrees to it, and closes the result. */
  async function approve(page, confirm, { name, result } = {}) {
    await button(dialog(page), confirm).waitFor();
    if (name) await screen(page, name);
    await button(dialog(page), confirm).click();
    if (result) await dialog(page).getByText(result).first().waitFor({ timeout: 25000 });
    await button(dialog(page), "Done").click({ timeout: 25000 });
    await gone(dialog(page));
  }
  const computer = async (user) => (await server(user, "me")).devices[0];

  journey("install and uninstall", "installer", "/p/" + SQL, async (page) => {
    const has = async () => (await computer("installer")).installed.toSorted();
    await button(page, "Install SQL Migration Review").click();
    await dialog(page)
      .getByText(/shared folder/)
      .waitFor();
    await screen(page, "reviewing an install");
    await button(dialog(page), "Cancel").click();
    await gone(dialog(page));
    assert.deepEqual(await has(), []);
    // The connection drops twice while the helper works: the answer to the approval is lost, then a question.
    const lost = [];
    await page.route("**/api/v2/device-review", async (route) => {
      const { op, phase } = route.request().postDataJSON();
      const step = op === "wait" ? phase : op;
      if (lost.includes(step) || !["approve", "applying"].includes(step)) return route.fallback();
      lost.push(step);
      if (step === "approve") await route.fetch();
      return route.abort("internetdisconnected");
    });
    await button(page, "Install SQL Migration Review").click();
    await button(dialog(page), "Install for OpenCode").click();
    await copies(
      button(dialog(page), "Copy /official-sql-migration-review"),
      "/official-sql-migration-review",
    );
    assert.deepEqual(lost, ["approve", "applying"]);
    // The approval had arrived, so the server refused it the second time.
    assert.deepEqual(page.problems.splice(0), ["HTTP 409 POST /api/v2/device-review"]);
    await screen(page, "installed");
    await button(dialog(page), "Done").click();
    assert.deepEqual(await has(), [SQL]);
    await copies(
      button(page, "Copy /official-sql-migration-review").first(),
      "/official-sql-migration-review",
    );
    await button(page, "Uninstall SQL Migration Review").click();
    await approve(page, "Uninstall plugin", { name: "reviewing an uninstall" });
    await button(page, "Install SQL Migration Review").waitFor();
    assert.deepEqual(await has(), []);

    await page.goto(lab.url + "/explore");
    await button(page, "Install Meeting Notes & Action Items").click();
    await approve(page, "Install for OpenCode");
    await link(page.locator("article").filter({ hasText: "Meeting Notes" }), "Installed").click();
    await page.waitForURL("**/installed");
    await button(page, /^Meeting Notes/).click();
    await button(page, /^Copy \/developer-meeting-notes/).click();

    // A bundle with a server that needs a key.
    await page.goto(lab.url + "/bundles/data-team/starter-kit");
    await copies(button(page, "Copy share link"), /\/bundles\/data-team\/starter-kit$/);
    await text(page, "About this bundle").click();
    await button(page, "Install Data Engineering Starter Kit").click();
    await dialog(page)
      .getByText(/WAREHOUSE_API_KEY=/)
      .waitFor();
    await approve(page, /^Install for OpenCode$/, { name: "reviewing a bundle" });
    await says(page, "All 3 installed");
    assert.equal((await has()).length, 4);

    await page.goto(lab.url + "/installed");
    await button(page, /^Analytics Warehouse MCP/).click();
    await button(page, "Remove from OpenCode").click();
    await approve(page, "Remove access");
    await button(page, "Allow in OpenCode").click();
    await approve(page, "Allow in OpenCode");
    await button(page, "Remove from OpenCode").waitFor();
    await screen(page, "an installed server");
    await button(page, "Uninstall Analytics Warehouse MCP").click();
    await approve(page, "Uninstall plugin");
    assert.equal((await has()).length, 3);
  });

  journey("manage a computer", "operator", "/installed", async (page) => {
    const agents = async () => (await computer("operator")).agents.toSorted().join();
    const agent = (name, checked) =>
      page.getByRole("switch", { name: "Marketplace connection for " + name, checked });
    await button(page, "Scan again").click();
    await says(page, /^Found 2 agents/);
    await agent("Claude Code", false).click();
    await agent("Claude Code", true).waitFor({ timeout: 25000 });
    assert.equal(await agents(), "claude-code,opencode");
    await screen(page, "two agents");
    await agent("OpenCode", true).click();
    await approve(page, "Disconnect OpenCode", { name: "disconnecting an agent" });
    await agent("OpenCode", false).waitFor();
    assert.equal(await agents(), "claude-code");
    // The last agent can only be replaced.
    await agent("Claude Code", true).click();
    await says(page, "Choose an agent to replace Claude Code.");
    await button(page, "Cancel").click();
    await agent("Claude Code", true).click();
    await button(page, "OpenCode").click();
    await approve(page, "Switch to OpenCode", { name: "switching agents" });
    await agent("OpenCode", true).waitFor();
    assert.equal(await agents(), "opencode");

    // A computer that has not reported for a day. Only the time it last reported is made up.
    await page.route("**/api/v2/me", async (route) => {
      const response = await route.fetch();
      const me = await response.json();
      for (const d of me.devices) d.lastSeenAt = new Date(Date.now() - 86400000).toISOString();
      await route.fulfill({ response, json: me });
    });
    await page.reload();
    await says(page, "Sync overdue");
    await screen(page, "a computer that stopped reporting");
    await button(page, "Reconnect").click();
    await approve(page, "Reconnect Agent Plugins", { result: "This computer has checked in." });
    await page.unroute("**/api/v2/me");
    await page.reload();

    await button(page, /Manage$/).click();
    await copies(button(page, "Copy diagnostics"), /eval-desktop/);
    await button(page, "Uninstall Agent Plugins").click();
    await dialog(page).getByText("Stays untouched").waitFor();
    // Only an installed helper may remove itself, and the lab runs one straight from the build folder.
    const refusal = dialog(page).getByText(/^Only the installed copy/);
    await refusal.waitFor({ timeout: 25000 });
    await screen(page, "a helper that refuses");
    const asked = page.links.length;
    await button(dialog(page), "Try again").click();
    await until(
      () => page.links.length,
      (links) => links > asked,
      "The helper was not asked again",
    );
    await refusal.waitFor({ timeout: 25000 });
    await button(dialog(page), "Close").last().click();
    await gone(dialog(page));
  });

  for (const [user, name, title] of [
    ["developer", "Update Agent Plugins", "Update Agent Plugins"],
    ["visitor", "Connect my AI agents", "Connect your AI agents"],
  ])
    journey(`${name} from any page`, user, "/", async (page) => {
      for (const path of ["/", "/p/" + SQL, "/bundles/data-team/starter-kit"]) {
        await page.goto(lab.url + path);
        await button(page, name).first().click();
        await dialog(page).getByRole("heading", { name: title }).waitFor();
        await page.keyboard.press("Escape");
        await gone(dialog(page));
      }
    });
});

test("no control was left untried", () => {
  const left = unused();
  console.log(JSON.stringify(count()));
  assert.deepEqual(left, []);
});
