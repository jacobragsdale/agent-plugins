// Opens the built portal in Chromium, checks what is on the screen, and keeps count of its controls.
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { readdirSync, readFileSync, writeFileSync } from "node:fs";
import { createRequire } from "node:module";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

const root = fileURLToPath(new URL("../", import.meta.url));
const packages = join(root, "website/node_modules/.pnpm");
/** Playwright and axe come with @basis/ui, so the portal's own install already has them. */
function dependency(name) {
  const folder = readdirSync(packages).find((entry) => entry.startsWith(name + "@"));
  assert.ok(folder, `Install the portal's packages first: ${name} is missing`);
  return join(packages, folder, "node_modules", name);
}
const { chromium } = createRequire(import.meta.url)(dependency("playwright-core"));
const axe = readFileSync(join(dependency("axe-core"), "axe.min.js"), "utf8");

/** Written by evals/portal.py: the server's address, the output folder, and each person's groups and computer. */
export const lab = JSON.parse(readFileSync(process.env.PORTAL_LAB, "utf8"));
assert.equal(new URL(lab.url).hostname, "127.0.0.1", "The portal tests only run against the lab");

let browser;
const helpers = new Set();
const shots = [];
const seen = new Map();
const used = new Set();

export async function start() {
  browser = await chromium.launch({
    executablePath: process.env.CHROME_BIN || undefined,
    args: [
      "--disable-dev-shm-usage",
      "--renderer-process-limit=4",
      // Nothing here needs another host, and a browser looking for one can flood the machine's DNS.
      "--host-resolver-rules=MAP * ~NOTFOUND, EXCLUDE 127.0.0.1",
    ],
  });
}

export async function stop() {
  await browser?.close();
  for (const child of helpers) child.kill();
  const figure = ({ name, file }) =>
    `<figure><a href="${file}"><img loading="lazy" src="${file}"></a><figcaption>${name}</figcaption></figure>`;
  writeFileSync(
    join(lab.out, "index.html"),
    `<!doctype html><meta charset="utf-8"><title>Portal screens</title><style>
body{font:14px system-ui;margin:24px;display:grid;gap:24px;grid-template-columns:repeat(auto-fill,minmax(420px,1fr))}
figure{margin:0}img{width:100%;border:1px solid #ccc}</style>${shots.map(figure).join("\n")}`,
  );
}

/** Runs in the page. Reports every control on the screen, and each one a test uses, under a name without its data. */
function watchControls() {
  const selector = "button,input,select,textarea,summary,[role=tab],[role=switch],[role^=menuitem]";
  const visible = (el) =>
    el.checkVisibility({ visibilityProperty: true, opacityProperty: true }) &&
    !el.closest("[inert],[aria-hidden=true],[data-slot=code-editor],.sr-only");
  function area(el) {
    if (el.closest("header") && !el.closest("main")) return "header";
    if (el.closest('[aria-label="Notifications"]')) return "notification";
    const dialog = el.closest("[role=dialog]");
    if (dialog) return "dialog";
    if (el.closest("[role=menu]")) return "menu";
    if (el.closest("article")) return "card";
    if (el.closest('[aria-label="Plugin search"]')) return "search";
    return location.pathname
      .replace(/^\/(skills|mcp)?$/, "/explore")
      .replace(/^\/(p|bundles)\/.*/, "/$1/*")
      .replace(/^\/teams\/.*/, "/teams/*");
  }
  function name(el) {
    const text =
      el.getAttribute("aria-label") ||
      el.labels?.[0]?.innerText ||
      el.innerText ||
      el.placeholder ||
      "";
    const flat = text.replace(/\s+/g, " ").trim();
    if (el.closest("header") && el.matches("[aria-haspopup=menu]")) return "(account)";
    if (el.matches("main [aria-expanded]") && el.closest(".divide-y")) return "(plugin row)";
    if (/\/$/.test(flat)) return "(folder)";
    if (/ [\d.]+ [KM]?B$/.test(flat)) return "(file)";
    return flat
      .replace(/^Cop(y|ied) \/.*/, "Copy (command)")
      .replace(/^Ask .*/, "Ask (agent)")
      .replace(/^Show ap_.*/, "Show (token)")
      .replace(
        /^(Install|Uninstall|Hide|Edit role for|Edit|Delete|Remove|Revoke|Repair|Approve|Reject|Review & install|Review note for|Allow in|Remove from|Marketplace connection for) (?!Package$|Official$|verification$|Agent Plugins$).+/,
        "$1 …",
      )
      .replace(/^Preview files .*/, "Preview files")
      .replace(/^Synced .*|^Sync .*/, "Manage")
      .replace(/ \(\d+\)| \d+$/g, "")
      .replace(/^v?\d+(\.\d+)+$/, "(version)")
      .slice(0, 60);
  }
  const id = (el) => `${area(el)} › ${el.getAttribute("role") || el.localName} “${name(el)}”`;
  // A disabled control can't be used, and "Copied" or "Saving…" is another control's moment of feedback.
  window.__controls = () =>
    [
      ...new Set(
        [...document.querySelectorAll(selector)]
          .filter((el) => visible(el) && !el.disabled)
          .map(id),
      ),
    ].filter((control) => !/“Copied”$|\S…”$/.test(control));
  for (const type of ["click", "input", "change"])
    document.addEventListener(
      type,
      (event) => {
        const el = event.target.closest?.(selector);
        if (el) window.__report(id(el), window.__controls());
      },
      true,
    );
}

/** Opens a page as one of the lab's people. */
export async function visit(user, path, { width = 1280, dark = false } = {}) {
  const person = lab.people[user] ?? {};
  const context = await browser.newContext({
    acceptDownloads: true,
    colorScheme: dark ? "dark" : "light",
    extraHTTPHeaders: { "X-Dev-User": user, "X-Dev-Groups": person.groups ?? "" },
    permissions: ["clipboard-read", "clipboard-write"],
    reducedMotion: "reduce",
    viewport: { width, height: 900 },
  });
  const page = await context.newPage();
  page.setDefaultTimeout(8000);
  page.user = user;
  page.problems = [];
  page.links = [];
  page.questions = [];
  page.answer = true;
  await page.exposeBinding("__report", (_source, id, controls) => {
    used.add(id);
    for (const control of controls) seen.set(control, seen.get(control) ?? path);
  });
  await page.addInitScript(watchControls);
  await page.route("**/*", (route) => {
    const url = new URL(route.request().url());
    return url.origin === lab.url || url.protocol === "blob:" ? route.continue() : route.abort();
  });
  page.on("pageerror", (error) => page.problems.push(`exception: ${error}`));
  page.on("console", (message) => {
    // The browser and the page both repeat failed requests here. Those are counted below, with their address.
    if (
      message.type() === "error" &&
      !/^(Failed to load resource|\[telemetry\] error ApiError)/.test(message.text())
    )
      page.problems.push(`console: ${message.text()}`);
  });
  page.on("response", (response) => {
    // The lab has no installer to download.
    if (response.status() >= 400 && !response.url().includes("/downloads/"))
      page.problems.push(
        `HTTP ${response.status()} ${response.request().method()} ${new URL(response.url()).pathname}`,
      );
  });
  page.on("dialog", (dialog) => {
    page.questions.push(dialog.message());
    return page.answer ? dialog.accept() : dialog.dismiss();
  });
  // A notification can cover a button, and stays for as long as the pointer is on it. People close it first.
  await page.addLocatorHandler(
    page.getByLabel("Close notification").first(),
    (close) => close.click({ timeout: 1500 }).catch(() => {}),
    { noWaitAfter: true },
  );
  // Stands in for the operating system, which would hand the link to the helper on this person's computer.
  const session = await context.newCDPSession(page);
  await session.send("Page.enable");
  session.on("Page.frameRequestedNavigation", ({ url }) => {
    if (!url.startsWith("agent-plugins://")) return;
    page.links.push(url);
    if (person.env && url.startsWith("agent-plugins://review/")) helper(user, "handle-link", url);
  });
  await page.goto(lab.url + path);
  await page.locator("main").waitFor();
  return page;
}

/** Runs the real helper on a person's computer. */
export function helper(user, ...args) {
  const { cwd, env } = lab.people[user];
  const child = spawn(join(root, "target/debug/agent-plugins"), [...args, "--json"], {
    cwd,
    env,
    stdio: ["ignore", "pipe", "ignore"],
  });
  helpers.add(child);
  let output = "";
  child.stdout.on("data", (chunk) => (output += chunk));
  return new Promise((resolve) =>
    child.on("close", () => {
      helpers.delete(child);
      resolve(output ? JSON.parse(output) : null);
    }),
  );
}

/** What the server says, past the page and its cache. */
export async function server(user, path) {
  const response = await fetch(`${lab.url}/api/v2/${path}`, {
    headers: { "X-Dev-User": user, "X-Dev-Groups": lab.people[user]?.groups ?? "" },
  });
  return response.ok ? response.json() : { status: response.status };
}

/** Runs in the page. Things a person would see as broken. */
function layoutProblems() {
  const found = [];
  const label = (el) =>
    `${el.localName} “${(el.getAttribute("aria-label") || el.innerText || el.placeholder || "").trim().slice(0, 50)}”`;
  const shown = (el) =>
    el.checkVisibility({ visibilityProperty: true, opacityProperty: true }) &&
    !el.closest("[inert],[aria-hidden=true],[data-slot=code-editor],.sr-only");
  if (document.documentElement.scrollWidth > innerWidth) found.push("the page scrolls sideways");
  const main = document.querySelector("main");
  if (!main?.innerText.trim()) found.push("the page is blank");
  // @basis/ui names its own "Page not found" screen with a title that isn't a heading.
  if (!document.querySelector("h1,[data-slot=empty-title]")) found.push("there is no heading");
  if (!document.title.includes("Agent Plugins"))
    found.push(`the tab is called “${document.title}”`);
  const nonsense = document.body.innerText.match(
    /.{0,20}(undefined|\bNaN\b|\[object |Invalid Date).{0,20}/,
  );
  if (nonsense) found.push(`it says “${nonsense[0]}”`);
  for (const img of document.images)
    if (img.complete && !img.naturalWidth) found.push(`broken picture ${img.getAttribute("src")}`);
  const scroll = scrollY;
  const dialog = [...document.querySelectorAll("[role=dialog],[role=menu]")].filter(shown).at(-1);
  for (const el of (dialog ?? document).querySelectorAll(
    "a[href],button,input,select,textarea,summary,h1,h2,h3",
  )) {
    // The link past the menu stays off the screen until someone tabs to it.
    if (!shown(el) || el.matches('[href="#content"]')) continue;
    const style = getComputedStyle(el);
    if (
      el.scrollWidth > el.clientWidth + 1 &&
      el.clientWidth &&
      style.overflowX !== "visible" &&
      style.textOverflow !== "ellipsis" &&
      !el.matches("input,select,textarea")
    )
      found.push(`cut off: ${label(el)}`);
    if (el.matches("h1,h2,h3")) continue;
    el.scrollIntoView({ block: "center", behavior: "instant" });
    const box = el.getClientRects()[0];
    if (!box?.width) continue;
    if (box.left < -1 || (box.right > innerWidth + 1 && !el.closest("table")))
      found.push(`off the screen: ${label(el)}`);
    if (style.pointerEvents === "none" || el.disabled) continue;
    const top = document.elementFromPoint(box.left + box.width / 2, box.top + box.height / 2);
    // A card's heading link covers the whole card, and a label may cover its own input.
    if (
      top &&
      !el.contains(top) &&
      !top.contains(el) &&
      ![...(el.labels ?? [])].some((l) => l.contains(top)) &&
      !(el.closest("article") && top.closest("article") === el.closest("article")) &&
      !top.closest('[aria-label="Notifications"]')
    )
      found.push(`covered by ${label(top)}: ${label(el)}`);
  }
  scrollTo({ top: scroll, behavior: "instant" });
  return found;
}

export async function picture(page, name) {
  const file = name.replace(/[^\w.-]+/g, "-") + ".png";
  shots.push({ file, name });
  await page.screenshot({
    animations: "disabled",
    caret: "hide",
    fullPage: true,
    path: join(lab.out, file),
  });
}

/** Checks the screen as it is now, counts its controls, and takes a picture. */
export async function screen(page, name, { allow } = {}) {
  await page.waitForLoadState("networkidle").catch(() => {});
  await page.waitForFunction(
    () =>
      document.querySelector("main") &&
      !document.querySelector("[data-slot=skeleton],[aria-busy=true]"),
  );
  await page.evaluate(async () => {
    // A menu that just opened starts to fade in on the next frame.
    for (let i = 0; i < 2; i++) await new Promise(requestAnimationFrame);
    const ending = document
      .getAnimations()
      .filter((a) => a.effect?.getTiming().iterations !== Infinity);
    await Promise.allSettled(ending.map((a) => a.finished));
  });
  if (allow) page.problems = page.problems.filter((problem) => !allow.test(problem));
  for (const control of await page.evaluate(() => window.__controls()))
    seen.set(control, seen.get(control) ?? name);
  const found = await page.evaluate(layoutProblems);
  await page.evaluate(axe);
  const failures = await page.evaluate(async () =>
    // @basis/ui hides its notifications from screen readers and announces them separately, which axe can't tell.
    (
      await axe.run(
        { exclude: '[aria-label="Notifications"]' },
        { resultTypes: ["violations"], runOnly: ["wcag2a", "wcag2aa"] },
      )
    ).violations.flatMap(({ id, nodes }) =>
      nodes.map((node) => `accessibility: ${id} at ${node.target}`),
    ),
  );
  await picture(page, name);
  assert.deepEqual([...new Set([...page.problems, ...found, ...failures])], [], name);
}

/** Every control the tests saw and never used. */
export function unused() {
  return [...seen]
    .filter(([control]) => !used.has(control))
    .map(([control, where]) => `${control} (${where})`)
    .sort();
}
export const count = () => ({ screens: shots.length, controls: seen.size });
