// Exercise actual built portal + helper on loopback. CDP only replaces OS protocol registration.
import { createRequire } from "node:module";
import { spawn } from "node:child_process";
import { readdirSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
const root = fileURLToPath(new URL("../", import.meta.url));
const modules = join(root, "website/node_modules/.pnpm");
const installed = readdirSync(modules).find((p) => /^playwright-core@\d/.test(p));
const { chromium } = createRequire(import.meta.url)(
  join(modules, installed, "node_modules/playwright-core"),
);
const url = process.argv[2];
if (new URL(url).hostname !== "127.0.0.1" || !process.env.AGENT_PLUGINS_QA_ROOT)
  throw Error("Expected isolated lab");
const browser = await chromium.launch({
  executablePath: process.env.CHROME_BIN || undefined,
  args: ["--disable-dev-shm-usage", "--renderer-process-limit=2"],
});
const owned = new Set();
try {
  const page = await browser.newPage({
    extraHTTPHeaders: { "X-Dev-User": process.env.AGENT_PLUGINS_DEV_USER },
  });
  page.setDefaultTimeout(10000);
  await page.route("**/*", (route) =>
    new URL(route.request().url()).origin === new URL(url).origin
      ? route.continue()
      : route.abort(),
  );
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Page.enable");
  let dispatches = 0;
  cdp.on("Page.frameRequestedNavigation", ({ url: link }) => {
    if (!/^agent-plugins:\/\/review\/[a-f0-9-]{36}\/[a-f0-9]{64}$/.test(link)) return;
    dispatches++;
    const child = spawn(join(root, "target/debug/agent-plugins"), ["handle-link", link, "--json"], {
      stdio: "ignore",
    });
    owned.add(child);
    child.on("exit", () => owned.delete(child));
  });
  await page.goto(url);
  const dialog = page.getByRole("dialog");
  const button = "Install for OpenCode";
  const open = async () => {
    await page.getByText(button, { exact: true }).first().click();
    await dialog.getByText("Install SQL Migration Review?", { exact: true }).waitFor();
    await dialog.getByText(/shared folder/).waitFor();
  };
  await open();
  await dialog.getByText("Cancel", { exact: true }).click();
  await dialog.waitFor({ state: "hidden" });
  await page.getByText(button, { exact: true }).waitFor();
  await open();
  await dialog.getByText(button, { exact: true }).click();
  await page
    .getByText(/Uninstall/)
    .first()
    .waitFor();
  console.log(JSON.stringify({ dispatches }));
} finally {
  await browser.close();
  for (const child of owned) child.kill();
}
