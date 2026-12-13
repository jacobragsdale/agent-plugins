"use strict";
/* Interactive figures for the agent-plugins design page. Every label, rule,
   error message, edge, and file path comes from FACTS in facts.js. */
{
  const { $, $$, esc, md, press, pickable } = Kit;

  /* Keeps a dynamic caption panel at the height of its tallest state so the page does not jump. */
  function fitHeight(el, render, items) {
    let fitted = 0;
    const fit = () => {
      if (!el.clientWidth || el.clientWidth === fitted) return;
      fitted = el.clientWidth;
      const probe = el.cloneNode(false);
      probe.removeAttribute("aria-live");
      probe.style.cssText = `position:absolute;visibility:hidden;min-height:0;width:${el.offsetWidth}px`;
      el.parentElement.append(probe);
      el.style.minHeight = Math.max(...items.map(item => {
        probe.innerHTML = render(item);
        return probe.offsetHeight;
      })) + "px";
      probe.remove();
    };
    new ResizeObserver(fit).observe(el);
    fit();
  }

  /* Highlights one literal substring inside escaped source text with <mark>. */
  function markCode(text, needle) {
    const safe = esc(text);
    if (!needle) return safe;
    const safeNeedle = esc(needle);
    return safe.replace(safeNeedle, `<mark>${safeNeedle}</mark>`);
  }

  /* 1. End-to-end package lifecycle (lanes + stepper) */
  Kit.lanes($("#lifecycle-fig"), FACTS.lifecycle);
  Kit.stepper($("#lifecycle figure"), {
    steps: FACTS.lifecycle.steps,
    questions: [
      ["What happens", "what"],
      ["Where it runs", "runs_in"],
      ["If it fails", "fail"],
      ["What it leaves", "leaves"]
    ]
  });

  /* 2. Package types and security boundaries (summary table + interactive error gallery) */
  $("#policy-table tbody").innerHTML = FACTS.policy.summary.map(r => `
    <tr>
      <td data-l="Item">${md(r.item)}</td>
      <td data-l="Status"><span class="tag"${r.role ? ` data-role="${esc(r.role)}"` : ""}>${esc(r.disposition)}</span></td>
      <td data-l="Rule">${md(r.rule)}</td>
    </tr>`).join("");

  {
    const fig = $("#policy figure");
    const chipsBox = $("#policy-chips");
    const body = $("#policy-view");
    const cap = $("figcaption", fig);
    const cases = FACTS.policy.cases;
    chipsBox.innerHTML = cases.map(c => `<button class="chip" data-case="${esc(c.id)}">${esc(c.label)}</button>`).join("");
    const btns = $$("[data-case]", chipsBox);
    const renderCap = c => `<dl class="kv-grid"><div><dt>Why</dt><dd>${md(c.why)}</dd></div></dl>`;
    const show = id => {
      const c = cases.find(x => x.id === id) || cases[0];
      press(btns, btns.find(b => b.dataset.case === c.id));
      $(".fig-bar .t", fig).textContent = c.label;
      body.innerHTML = `
        <div class="src"><b>${esc(c.file)}</b><pre><code>${markCode(c.snippet, c.mark)}</code></pre></div>
        <div class="say"${c.role ? ` data-role="${esc(c.role)}"` : ""}>${esc(c.message)}</div>`;
      cap.innerHTML = renderCap(c);
    };
    pickable(chipsBox, "data-case", show);
    fitHeight(cap, renderCap, cases);
    show(cases[0].id);
  }

  /* 3. Supported AI apps and adapter mapping (interactive presets + full matrix) */
  {
    const fig = $("#adapters figure");
    const chipsBox = $("#adapter-chips");
    const body = $("#adapter-view");
    const cap = $("figcaption", fig);
    const targets = FACTS.adapters.targets;
    chipsBox.innerHTML = targets.map(t => `<button class="chip" data-target="${esc(t.id)}">${esc(t.name)}</button>`).join("");
    const btns = $$("[data-target]", chipsBox);
    const renderCap = t => `<dl class="kv-grid">
      <div><dt>Dialect</dt><dd><code>${esc(t.dialect)}</code></dd></div>
      <div><dt>Reload boundary</dt><dd>${md(t.reload)}</dd></div>
    </dl>`;
    const show = id => {
      const t = targets.find(x => x.id === id) || targets[0];
      press(btns, btns.find(b => b.dataset.target === t.id));
      $(".fig-bar .t", fig).textContent = `${t.name} (${t.tier})`;
      const entryHtml = t.snippet
        ? `<div class="src"><b>Generated MCP entry</b><pre><code>${esc(t.snippet)}</code></pre></div>`
        : `<div class="say">${esc(t.unsupportedNote)}</div>`;
      body.innerHTML = `
        <dl class="kv-grid">
          <div><dt>Tier</dt><dd><span class="tag">${esc(t.tier)}</span></dd></div>
          <div><dt>Skills path</dt><dd>${md(t.skillPath)}</dd></div>
          <div><dt>Skill capability</dt><dd>${esc(t.skillCap)}</dd></div>
          <div><dt>MCP settings file</dt><dd>${md(t.mcpPath)}</dd></div>
          <div><dt>Format and key</dt><dd>${esc(t.mcpFormat)} / ${md(t.mcpKey)}</dd></div>
          <div><dt>Env reference syntax</dt><dd>${md(t.envSyntax)}</dd></div>
        </dl>
        ${entryHtml}`;
      cap.innerHTML = renderCap(t);
    };
    pickable(chipsBox, "data-target", show);
    fitHeight(cap, renderCap, targets);
    show(targets[0].id);

    $("#adapters-table tbody").innerHTML = targets.map(t => `
      <tr>
        <td data-l="App"><b>${esc(t.name)}</b></td>
        <td data-l="Tier"><span class="tag">${esc(t.tier)}</span></td>
        <td data-l="Skills">${md(t.skillPath)}</td>
        <td data-l="MCP file">${md(t.mcpPath)}</td>
        <td data-l="Format">${esc(t.mcpFormat)}</td>
        <td data-l="Key">${md(t.mcpKey)}</td>
      </tr>`).join("");
  }

  /* 4. Plan-then-apply sync engine (transactional flow + reconciliation scenarios) */
  {
    const flow = $("#sync-flow");
    const phases = FACTS.sync.phases;
    flow.setAttribute("role", "group");
    flow.setAttribute("aria-label", `Transactional apply flow with ${phases.length} stages: ${phases.map(p => p.title).join(", ")}.`);
    flow.innerHTML = phases.map(p => `
      <div class="box static${p.id === "rollback" ? " rollback" : ""}" data-phase="${esc(p.id)}" data-role="${esc(p.role)}">
        <b>${md(p.title)}</b>
        <span>${md(p.note)}</span>
      </div>`).join("");
    Kit.wires(flow, FACTS.sync.edges.map(([a, b, opt]) => [`[data-phase="${a}"]`, `[data-phase="${b}"]`, opt]));

    const fig = $("#sync figure");
    const chipsBox = $("#sync-chips");
    const cap = $("figcaption", fig);
    const scenarios = FACTS.sync.scenarios;
    chipsBox.innerHTML = scenarios.map(s => `<button class="chip" data-scenario="${esc(s.id)}">${esc(s.label)}</button>`).join("");
    const btns = $$("[data-scenario]", chipsBox);
    const renderCap = s => `<dl class="steps" style="--q:2">
      <div><dt>What happens <span class="tag"${s.role ? ` data-role="${esc(s.role)}"` : ""}>${esc(s.state)}</span></dt><dd>${md(s.what)}</dd></div>
      <div><dt>Result and side effects</dt><dd>${md(s.effect)}</dd></div>
      <div><dt>Backups</dt><dd>${md(s.backup)}</dd></div>
    </dl>`;
    const show = id => {
      const s = scenarios.find(x => x.id === id) || scenarios[0];
      press(btns, btns.find(b => b.dataset.scenario === s.id));
      $(".fig-bar .t", fig).textContent = `Scenario: ${s.label}`;
      $$("[data-phase]", flow).forEach(el => {
        el.classList.toggle("dim", !s.active.includes(el.dataset.phase));
      });
      cap.innerHTML = renderCap(s);
    };
    pickable(chipsBox, "data-scenario", show);
    fitHeight(cap, renderCap, scenarios);
    show(scenarios[0].id);
  }

  /* 5. Remote MCP bridge (topology diagram + interactive runtime control presets) */
  {
    const fig = $("#bridge figure");
    const diag = $("#bridge-diagram");
    const chipsBox = $("#bridge-chips");
    const cap = $("figcaption", fig);
    const nodes = FACTS.bridge.nodes;
    const controls = FACTS.bridge.controls;
    diag.setAttribute("role", "group");
    diag.setAttribute("aria-label", "Remote MCP bridge topology: an AI app talks stdio JSON-RPC to agent-plugins mcp-bridge, which resolves approved targets from state.db and cached packages, checks BridgePolicy and SystemTokens, streams HTTPS POST and SSE to the remote MCP server, and writes mcp_usage rows to state.db.");
    diag.innerHTML = nodes.map(n => `
      <div class="box static" data-bnode="${esc(n.id)}"${n.role ? ` data-role="${esc(n.role)}"` : ""} style="grid-column:${n.col};grid-row:${n.row}">
        <b>${md(n.title)}</b>
        <span>${md(n.note)}</span>
      </div>`).join("");
    Kit.wires(diag, FACTS.bridge.edges.map(([a, b, opt]) => [`[data-bnode="${a}"]`, `[data-bnode="${b}"]`, opt]));

    chipsBox.innerHTML = controls.map(c => `<button class="chip" data-bctrl="${esc(c.id)}">${esc(c.label)}</button>`).join("");
    const btns = $$("[data-bctrl]", chipsBox);
    const renderCap = c => `<dl class="steps" style="--q:1">
      <div><dt>Mechanism</dt><dd>${md(c.summary)}</dd></div>
      <div><dt>Enforcement and errors</dt><dd>${md(c.detail)}</dd></div>
    </dl>`;
    const show = id => {
      const c = controls.find(x => x.id === id) || controls[0];
      press(btns, btns.find(b => b.dataset.bctrl === c.id));
      $(".fig-bar .t", fig).textContent = c.label;
      $$("[data-bnode]", diag).forEach(el => {
        el.classList.toggle("dim", !c.focus.includes(el.dataset.bnode));
      });
      cap.innerHTML = renderCap(c);
    };
    pickable(chipsBox, "data-bctrl", show);
    fitHeight(cap, renderCap, controls);
    show(controls[0].id);
  }

  /* 6. Architecture map */
  {
    const fig = $("#architecture figure");
    const diag = $("#arch-diagram");
    const cap = $("figcaption", fig);
    const comps = FACTS.architecture.components;
    diag.setAttribute("role", "group");
    diag.setAttribute("aria-label", `${comps.length} subsystems of agent-plugins: ${comps.map(c => c.name.replace(/`/g, "")).join(", ")}.`);
    diag.innerHTML = comps.map(c => `
      <button class="box" data-comp="${esc(c.id)}" data-role="${esc(c.role)}" style="grid-column:${c.col};grid-row:${c.row}">
        <b>${md(c.name)}</b>
        <span>${esc(c.kind)}</span>
      </button>`).join("");
    Kit.wires(diag, FACTS.architecture.edges.map(([a, b, opt]) => [`[data-comp="${a}"]`, `[data-comp="${b}"]`, opt]));
    const btns = $$("[data-comp]", diag);
    const renderCap = c => `<dl class="steps" style="--q:2">
      <div><dt>Owns</dt><dd>${md(c.owns)}</dd></div>
      <div><dt>Talks to</dt><dd>${md(c.talks)}</dd></div>
      <div><dt>Boundary</dt><dd>${md(c.boundary)}</dd></div>
    </dl>`;
    const show = id => {
      const c = comps.find(x => x.id === id) || comps[0];
      press(btns, btns.find(b => b.dataset.comp === c.id));
      $(".fig-bar .t", fig).textContent = `${c.name.replace(/`/g, "")} (${c.kind})`;
      cap.innerHTML = renderCap(c);
    };
    pickable(diag, "data-comp", show);
    fitHeight(cap, renderCap, comps);
    show("core");
  }

  /* 7. CLI and CI surface (filterable effect matrix + exit code grid) */
  {
    const fig = $("#cli figure");
    const filterBar = $("#cli-filter");
    const tbody = $("#cli-matrix tbody");
    const cap = $("figcaption", fig);
    const cmds = FACTS.cli.commands;
    const groups = [
      ["all", "All"],
      ["discover", "Discovery"],
      ["install", "Install and MCP"],
      ["ci", "Authoring and CI"],
      ["govern", "Governance"]
    ];
    filterBar.innerHTML = groups.map(([id, label]) => `<button class="chip" data-group="${id}">${label}</button>`).join("");
    const gBtns = $$("[data-group]", filterBar);
    const dot = (on, role, label) => `<span class="dot${on ? " on" : ""}"${on && role ? ` data-role="${role}"` : ""} title="${esc(label)}"></span>`;
    const renderCap = c => `<dl class="steps" style="--q:1">
      <div><dt>Syntax and behavior</dt><dd><code>${esc(c.syntax)}</code><br>${md(c.summary)}</dd></div>
      <div><dt>Exit codes</dt><dd>${md(c.exits)}</dd></div>
    </dl>`;
    let currentCmd = cmds[0].id;
    const selectCmd = id => {
      const c = cmds.find(x => x.id === id) || cmds[0];
      currentCmd = c.id;
      $$("tr[data-cmd]", tbody).forEach(tr => tr.setAttribute("aria-pressed", String(tr.dataset.cmd === c.id)));
      $(".fig-bar .t", fig).textContent = `agent-plugins ${c.cmd}`;
      cap.innerHTML = renderCap(c);
    };
    const renderRows = group => {
      press(gBtns, gBtns.find(b => b.dataset.group === group));
      const shown = group === "all" ? cmds : cmds.filter(c => c.group === group);
      tbody.innerHTML = shown.map(c => `
        <tr data-cmd="${esc(c.id)}" role="button" tabindex="0" aria-pressed="${String(c.id === currentCmd)}">
          <td data-l="Command"><code>${esc(c.cmd)}</code></td>
          <td class="c" data-l="Calls API">${dot(c.api, "registry", c.api ? "Calls marketplace API" : "Local only")}</td>
          <td class="c" data-l="Writes state">${dot(c.state, "local", c.state ? "Writes state.db" : "Does not write state.db")}</td>
          <td class="c" data-l="Edits apps">${dot(c.apps, "agent", c.apps ? "Edits AI app files" : "Leaves AI app files untouched")}</td>
          <td class="c" data-l="Validator">${dot(c.validator, "", c.validator ? "Runs validator" : "Does not run validator")}</td>
          <td class="c" data-l="Confirm">${dot(c.confirm, "", c.confirm ? "Requires flag without TTY" : "No confirmation prompt")}</td>
        </tr>`).join("");
      if (!shown.some(c => c.id === currentCmd)) selectCmd(shown[0].id);
    };
    pickable(filterBar, "data-group", renderRows);
    pickable(tbody, "data-cmd", selectCmd);
    fitHeight(cap, renderCap, cmds);
    renderRows("all");
    selectCmd(cmds[0].id);

    $("#cli-exits").innerHTML = FACTS.cli.exits.map(e => `
      <div class="exit-card">
        <b>Exit ${esc(e.code)}</b> <span class="tag">${esc(e.name)}</span>
        <p>${md(e.meaning)}</p>
      </div>`).join("");
  }

  /* 8. Local files and repository layout (interactive tree with task chips) */
  {
    const fig = $("#files figure");
    const modeBar = $("#files-mode");
    const taskBar = $("#files-tasks");
    const list = $("#files-tree");
    const cap = $("figcaption", fig);
    const modes = [
      ["machine", "Developer machine"],
      ["repo", "Repository layout"]
    ];
    modeBar.innerHTML = modes.map(([id, label]) => `<button data-fmode="${id}">${label}</button>`).join("");
    const mBtns = $$("[data-fmode]", modeBar);
    let currentMode = "machine";
    let currentTask = "all";

    const render = () => {
      const data = FACTS.files[currentMode];
      press(mBtns, mBtns.find(b => b.dataset.fmode === currentMode));
      $(".fig-bar .t", fig).textContent = currentMode === "machine" ? "Files on a developer machine" : "Repository directories";
      const allTasks = [{ id: "all", label: "Show all", paths: [] }, ...data.tasks];
      taskBar.innerHTML = allTasks.map(t => `<button class="chip" data-ftask="${esc(t.id)}">${esc(t.label)}</button>`).join("");
      const tBtns = $$("[data-ftask]", taskBar);
      const active = data.tasks.find(t => t.id === currentTask);
      press(tBtns, tBtns.find(b => b.dataset.ftask === (active ? active.id : "all")));
      list.innerHTML = data.paths.map(p => {
        const hit = active ? active.paths.includes(p.id) : false;
        const dim = active ? !hit : false;
        return `<li data-role="${esc(p.role)}" class="${hit ? "hit" : dim ? "dim" : ""}">
          <span class="p">${md(p.path)}</span>
          <span class="d">${md(p.note)}</span>
        </li>`;
      }).join("");
      cap.textContent = active
        ? `Highlighting ${active.paths.length} locations for "${active.label}".`
        : `Showing all ${data.paths.length} locations. Select a task above to highlight the files it touches.`;
    };

    pickable(modeBar, "data-fmode", id => {
      currentMode = id;
      currentTask = "all";
      render();
    });
    pickable(taskBar, "data-ftask", id => {
      currentTask = id;
      render();
    });
    render();
  }

  Kit.toc();
  Kit.footer($("footer"), FACTS);
}
