// Test the archived view using OpenIDEA's frame bridge, theme and WASM replies.
const assert = require("node:assert/strict");
const { execFileSync } = require("node:child_process");
const { readFileSync, mkdirSync } = require("node:fs");
const { join } = require("node:path");
const { chromium } = require("playwright-core");
const fixture = require("../../dist/window-fixture.json");
const ide = process.env.OPENIDEA_SOURCE;
const archive = process.env.COMPOSE_HELPER_ARCHIVE;
const bridge = readFileSync(join(ide, "src/features/plugins/views/frame-bridge.js"), "utf8").trim().replace(/;$/, "");
const tokens = readFileSync(join(ide, "src/styles/tokens.css"), "utf8");
const origin = "http://openidea-plugin.localhost";

async function exercise(browser) {
  const page = await browser.newPage({ viewport: { width: 325, height: 605 }, deviceScaleFactor: 2 });
  page.setDefaultTimeout(4500);
  const errors = [];
  page.on("pageerror", e => errors.push(e.message));
  page.on("console", msg => { if (msg.type() === "error") errors.push(msg.text()); });
  await page.addInitScript({ path: require.resolve("axe-core/axe.min.js") });
  await page.route("**/*", route => {
    const url = new URL(route.request().url());
    assert.equal(url.origin, origin);
    const file = url.pathname.substring(1);
    assert.ok(["index.html", "sidebar.js", "style.css"].includes(file));
    const body = execFileSync("unzip", ["-p", archive, `web/${file}`], { encoding: "utf8" });
    if (file !== "index.html") {
      return route.fulfill({ contentType: file.endsWith(".js") ? "text/javascript" : "text/css", body });
    }
    return route.fulfill({
      contentType: "text/html",
      headers: { "Content-Security-Policy": `sandbox allow-scripts; default-src 'none'; script-src ${origin} 'unsafe-inline'; style-src ${origin}` },
      body: body.replace("<head>", () => `<head><script>(${bridge})(null)</script>`),
    });
  });
  await page.setContent("<!doctype html><style>body{margin:0}iframe{display:block;width:100vw;height:100vh;border:none}</style>");
  await page.evaluate(({ fixture, origin, tokens }) => {
    const themeSheet = document.createElement("style");
    themeSheet.textContent = tokens.replace(/@import[^;]*;/g, "");
    document.head.append(themeSheet);
    const frame = document.createElement("iframe");
    frame.sandbox = "allow-scripts";
    frame.src = `${origin}/index.html`;
    const send = msg => frame.contentWindow.postMessage({ tag: "openidea-view", ...msg }, "*");
    window.reply = body => send({ text: JSON.stringify(body) });
    window.theme = (theme, size = 13) => {
      document.documentElement.dataset.theme = theme;
      const style = getComputedStyle(document.documentElement);
      const vars = { "--openidea-font-size": size + "px" };
      for (const token of ["bg-island", "fg", "fg-muted", "bg-hover", "accent", "link", "warning", "bg-field", "border", "border-button", "focus-ring"]) {
        const value = style.getPropertyValue("--" + token).trim();
        if (value) vars["--openidea-" + (token === "bg-island" ? "bg" : token)] = value;
      }
      send({ theme: { dark: theme !== "light", vars } });
    };
    window.actions = [];
    window.addEventListener("message", e => {
      if (e.source !== frame.contentWindow || !e.data.text) return;
      const req = JSON.parse(e.data.text);
      actions.push(req);
      const result = {
        refresh: fixture.first, open: { opened: true },
        profile: req.profile === "*" ? fixture.all : req.profile ? fixture.dev : fixture.first,
        file: req.index ? fixture.second : fixture.first,
      };
      reply(window.override || result[req.action]);
    });
    document.body.append(frame);
  }, { fixture, origin, tokens });

  const frame = page.frameLocator("iframe");
  const el = selector => frame.locator(selector);
  const btn = name => frame.getByRole("button", { name, exact: true });
  const last = () => page.evaluate(() => actions.at(-1));
  const fit = async () => {
    assert.equal(await el("body").evaluate(() => innerWidth), page.viewportSize().width);
    const overflow = await el("body").evaluate(body => [body, ...body.querySelectorAll("header, .filters, .toolbar, .row, .detail, main, .port-row, footer")]
      .filter(el => el.scrollWidth > el.clientWidth + 1).map(el => el.className || el.tagName));
    assert.deepEqual(overflow, []);
  };
  const capture = async name => {
    await fit();
    mkdirSync("dist/previews", { recursive: true });
    await page.screenshot({ path: `dist/previews/${name}.png` });
  };
  const audit = async () => {
    const problems = await el("body").evaluate(async () => {
      const { violations } = await axe.run(document, { preload: false,
        runOnly: { type: "tag", values: ["wcag2a", "wcag2aa", "wcag21a", "wcag21aa", "wcag22aa"] },
        resultTypes: ["violations"] });
      return violations.map(v => [v.id, v.nodes.slice(0, 3).map(n => [n.target, n.failureSummary])]);
    });
    assert.deepEqual(problems, []);
  };
  const simulate = async data => {
    await page.evaluate(data => reply(data), data);
  };

  await el("button[title='api details']").waitFor();
  await page.evaluate(() => theme("light"));
  await el("html[data-theme=light]").waitFor();
  assert.deepEqual(await last(), { action: "refresh" });
  assert.deepEqual(await el(".name").allTextContents(), ["cache", "db", "api", "web", "worker"]);
  const tree = await el("body").ariaSnapshot();
  for (const word of ["tablist", "Compose file", "searchbox", "Starts first", "Order unresolved", "api :8080 details"]) {
    assert.ok(tree.includes(word), tree);
  }
  await el("button[title='api details']").focus();
  await page.keyboard.press("Enter");
  await frame.getByText("Wait for health", { exact: true }).waitFor();
  await frame.getByText("Used by", { exact: true }).waitFor();
  await capture("services");
  await audit();
  await el(".details").getByRole("button", { name: /Open db at line/ }).click();
  assert.deepEqual(await last(), { action: "open", revision: fixture.first.revision,
    index: fixture.first.stack.services.find(s => s.name === "db").at.id });
  await el("#query").fill("store");
  assert.deepEqual(await el(".name").allTextContents(), ["db"]);
  await el("button[title='db details']").click();
  await btn("Open store at line 35").click();
  assert.equal((await last()).index, fixture.first.stack.services.find(s => s.name === "db").resources[0].at.id);
  assert.ok(!(await el("#panel").innerText()).includes("/var/lib/postgresql"));
  await capture("volume");
  await audit();
  await el("#query").press("Escape");
  assert.equal(await el("#query").inputValue(), "");
  assert.equal(await el(".service").count(), 5);
  const focused = () => el("body").evaluate(() => document.activeElement.title);
  await el("#query").press("ArrowDown");
  assert.equal(await focused(), "cache details");
  await page.keyboard.press("ArrowDown");
  assert.equal(await focused(), "db details");
  await page.keyboard.press("ArrowLeft");
  assert.equal(await el("button[title='db details']").getAttribute("aria-expanded"), "false");
  await page.keyboard.press("ArrowRight");
  assert.equal(await el("button[title='db details']").getAttribute("aria-expanded"), "true");
  await page.keyboard.press("Shift+Enter");
  assert.equal((await last()).index, fixture.first.stack.services.find(s => s.name === "db").at.id);
  await page.keyboard.press("Control+f");
  assert.equal(await el("#query").evaluate(node => document.activeElement === node), true);

  await el("#services").focus();
  await page.keyboard.press("ArrowRight");
  await el("#ports[aria-selected=true]").waitFor();
  assert.equal(await el(".port-row").count(), 4);
  await page.evaluate(() => theme("dark"));
  await el("html[data-theme=dark]").waitFor();
  await capture("ports-dark");
  await audit();
  await page.keyboard.press("/");
  assert.equal(await el("#query").evaluate(node => document.activeElement === node), true);
  await page.keyboard.type("8080");
  assert.equal(await el(".port-row").count(), 2);
  await page.keyboard.press("ArrowDown");
  assert.match(await focused(), /api 8080/);
  await page.keyboard.press("ArrowDown");
  assert.match(await focused(), /web 8080/);
  await page.keyboard.press("ArrowUp");
  assert.match(await focused(), /api 8080/);
  await page.keyboard.press("ArrowUp");
  assert.equal(await el("#query").evaluate(node => document.activeElement === node), true);
  await el("#query").fill("missing");
  await btn("Clear search").click();
  await el("#profile").selectOption("dev");
  await frame.getByText("Variable", { exact: true }).waitFor();
  assert.equal(await el(".port-row").count(), 6);
  assert.equal((await last()).action, "profile");
  await frame.getByText("8125", { exact: true }).waitFor();
  await el("#issues").click();
  await capture("issues-dark");
  await audit();
  await page.evaluate(() => theme("light"));
  await el("html[data-theme=light]").waitFor();
  await capture("issues");
  await el("#query").fill("Host port conflict");
  assert.equal(await el(".issue").count(), 1);
  await el("#query").fill("Unknown service");
  assert.equal(await el(".issue").count(), 1);
  await btn("Open worker:28").waitFor();
  await el("#query").press("Escape");
  assert.equal(await el(".issue").count(), 2);
  await btn("Open api:13").click();
  assert.equal((await last()).index, fixture.dev.stack.issues[0].at.id);
  await btn("Open web:4").click();
  assert.equal((await last()).index, fixture.dev.stack.issues[0].other.at.id);
  await el("#services").click();
  await btn("Show issues for worker").click();
  assert.equal(await el(".issue").count(), 1);
  assert.equal(await el("#query").inputValue(), "worker");
  await el("#file").selectOption("1");
  await el("#profile").waitFor({ state: "hidden" });
  assert.equal(await el("#query").inputValue(), "");
  assert.equal(await el(".service").count(), 1);
  await el("#ports").click();
  await frame.getByText("No port mappings").waitFor();
  await el("#issues").click();
  await frame.getByText("No issues found").waitFor();
  await page.evaluate(() => { window.override = { error: "changed" }; });
  await btn("Open YAML").click();
  await el("#notice").getByText(/file changed/).waitFor();
  await page.evaluate(() => { window.override = { error: "stale" }; });
  await el("#file").selectOption("0");
  await frame.getByText(/result is out of date/).waitFor();
  assert.equal(await el("#file").inputValue(), "1");
  await page.evaluate(() => { window.override = null; });
  await btn("Refresh results").click();
  await btn("worker details").waitFor();
  assert.equal(await el("#notice").isVisible(), false);
  await simulate(fixture.zh);
  await el("html[lang=zh-CN]").waitFor();
  await el("#issues").click();
  await frame.getByText("主机端口冲突", { exact: true }).waitFor();
  await frame.getByText(/显示上下文操作/).waitFor();
  await capture("issues-zh");
  await audit();
  await el("#query").fill("未知服务");
  assert.equal(await el(".issue").count(), 1);
  await el("#query").press("Escape");
  await simulate(fixture.dynamic);
  await el("html[lang=en]").waitFor();
  await el("#profile").waitFor();
  assert.deepEqual(await el("#profile option").allTextContents(), ["Default", "All profiles"]);
  await el("#services").click();
  await el("button[title='web details']").click();
  await frame.getByText(/Inactive profile/).waitFor();
  await btn("Open db at line 3").click();
  assert.equal((await last()).index, fixture.dynamic.stack.services[0].dependencies[0].inactive.id);
  await el("button[title='web details']").click();
  await el("#ports").click();
  assert.equal(await el(".port-row").count(), 3);
  assert.equal(await el(".port-row svg.warning").count(), 2);
  assert.equal(await el(".port-row").last().locator("svg.warning").count(), 0);
  await el("#issues").click();
  const conflict = fixture.dynamic.stack.issues[0];
  assert.equal(conflict.at.line, conflict.other.at.line);
  assert.notEqual(conflict.at.column, conflict.other.at.column);
  for (const at of [conflict.at, conflict.other.at]) {
    await btn(`Open web:${at.line}:${at.column}`).click();
    assert.equal((await last()).index, at.id);
  }
  await el("#profile").selectOption("*");
  await el("#services").click();
  await el("button[title='web details']").click();
  await frame.getByText("Variable requirement · Variable condition", { exact: true }).waitFor();
  assert.equal(await el(".service").count(), 2);
  assert.equal((await last()).profile, "*");
  await audit();
  await page.setViewportSize({ width: 228, height: 400 });
  await page.evaluate(() => theme("dark-hc", 20));
  await el("html[data-theme=dark]").waitFor();
  await fit();
  await audit();
  await simulate(fixture.ranges);
  await el("#ports").click();
  for (const q of ["9005", "8005"]) {
    await el("#query").fill(q);
    assert.equal(await el(".port-row").count(), 1);
  }
  await el("#query").fill("9011");
  assert.equal(await el(".port-row").count(), 0);
  await btn("Clear search").click();
  await el("#services").click();
  await btn("Show issues for web").click();
  assert.equal(await el(".issue").count(), 1);
  await frame.getByText("Duplicate dependency").waitFor();
  await el("#query").press("Escape");
  await frame.getByText("Invalid dependency requirement").waitFor();
  await frame.getByText("Check dependency condition").waitFor();
  await fit();
  await audit();
  await simulate(fixture.first);
  for (const tab of ["services", "ports", "issues"]) {
    await el(`#${tab}`).click();
    await fit();
  }
  await page.setViewportSize({ width: 325, height: 605 });
  await page.evaluate(() => theme("light"));
  await simulate({ files: [], zh: false });
  await frame.getByText("No Compose files found").waitFor();
  await audit();
  await simulate({ files: ["compose.yml"], file: 0, problem: "invalid", line: 42 });
  await frame.getByText(/Check YAML near line 42/).waitFor();
  await simulate({ error: "project" });
  await frame.getByText("Open a project, then refresh.").waitFor();
  assert.deepEqual(errors, []);
  console.log("Archived sidebar passed: keyboard, theme, zoom, profile, search, source navigation, error states, EN/zh-CN and axe checks.");
}

(async () => {
  // Match the cross-origin frame's scale to the test page's retina scale.
  const browser = await chromium.launch({ channel: "chrome", args: ["--force-device-scale-factor=2"] });
  try { await exercise(browser); } finally { await browser.close(); }
})().catch(err => { console.error(err); process.exitCode = 1; });
