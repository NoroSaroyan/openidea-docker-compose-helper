(() => {
  "use strict";
  const $ = id => document.getElementById(id);
  const panel = $("panel"), file = $("file"), query = $("query"), profile = $("profile");
  const tabs = [...document.querySelectorAll("[role=tab]")];
  const expanded = new Set();
  const collator = new Intl.Collator(undefined, { numeric: true });
  let page, stack, zh = false, mode = "services", pending, issueService;
  const t = (en, cn) => zh ? cn : en;
  const node = (tag, text, cls) => {
    const el = document.createElement(tag);
    if (text !== undefined) el.textContent = text;
    if (cls) el.className = cls;
    return el;
  };
  const button = (text, cls, click) => {
    const el = node("button", text, cls);
    el.addEventListener("click", click);
    return el;
  };
  const label = (el, text) => {
    el.setAttribute("aria-label", text);
    el.title = text;
  };
  const icons = {
    chevron: "M5.5 3 10.5 8 5.5 13",
    "service-icon": "m2 4 6-3 6 3v8l-6 3-6-3Zm0 0 6 3 6-3M8 7v8",
    warning: "M8 1.5 15 14H1ZM8 6v3m0 2.5v.1",
  };
  function icon(name) {
    const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    const path = document.createElementNS(svg.namespaceURI, "path");
    svg.setAttribute("viewBox", "0 0 16 16");
    svg.setAttribute("class", name);
    svg.setAttribute("aria-hidden", "true");
    path.setAttribute("d", icons[name]);
    svg.append(path);
    return svg;
  }
  function notice(text = "") {
    $("notice").textContent = text;
    $("notice").hidden = !text;
  }
  function empty(title, detail, action, fn) {
    const block = node("div", undefined, "empty");
    block.append(node("h2", title), node("p", detail));
    if (action) block.append(button(action, "text-button", fn));
    panel.append(block);
  }
  function request(action, args = {}) {
    if (pending) return;
    notice();
    file.disabled = profile.disabled = true;
    panel.setAttribute("aria-busy", "true");
    pending = setTimeout(() => {
      pending = undefined;
      file.disabled = profile.disabled = false;
      if (page) file.value = String(page.file);
      if (stack) profile.value = stack.profile;
      panel.removeAttribute("aria-busy");
      notice(t("OpenIDEA didn’t respond. Refresh to try again.", "OpenIDEA 未响应。请刷新后重试。"));
    }, 12000);
    const revision = action === "refresh" ? {} : { revision: page.revision };
    window.openidea.postMessage(JSON.stringify({ action, ...revision, ...args }));
  }
  const open = at => request("open", { index: at.id });
  function source(text, at, name, cls = "source") {
    const link = button(text, cls, () => open(at));
    const location = t(`Open ${name} at line ${at.line}`, `打开 ${name}，第 ${at.line} 行`);
    label(link, text === `${name}:${at.line}` ? t(`Open ${text}`, `打开 ${text}`) :
      cls === "line" ? `${text} · ${location}` : location);
    return link;
  }
  function select(modeId, focus = false) {
    mode = modeId;
    if (mode !== "issues") issueService = undefined;
    const hint = mode === "issues" ? t("Find issue or service", "查找问题或服务") :
      mode === "ports" ? t("Find service or port", "查找服务或端口") :
      t("Find service, port or resource", "查找服务、端口或资源");
    query.placeholder = mode === "services" ? t("Search services", "搜索服务") : hint;
    label(query, hint);
    for (const tab of tabs) {
      const current = tab.id === mode;
      tab.tabIndex = current ? 0 : -1;
      tab.setAttribute("aria-selected", String(current));
      if (current && focus) tab.focus();
    }
    panel.setAttribute("aria-labelledby", mode);
    panel.parentElement.scrollTop = 0;
    render();
  }
  const portName = p => p.invalid ? t("Check port", "检查端口") :
    p.variable ? t("Variable", "变量") : p.host || t("Automatic", "自动分配");
  const mapping = p => p.target ? `${portName(p)} → ${p.target}/${p.protocol}` : portName(p);
  const related = (issue, name) => issue.service === name || issue.other?.name === name;
  function issueButton(name) {
    const btn = button(undefined, "warning", () => {
      issueService = name;
      query.value = name;
      select("issues", true);
    });
    label(btn, t(`Show issues for ${name}`, `查看 ${name} 的问题`));
    btn.append(icon("warning"));
    return btn;
  }
  function details(service) {
    const box = node("div", undefined, "details");
    const waits = {
      started: t("Wait for start", "等待启动"), healthy: t("Wait for health", "等待健康检查"),
      completed: t("Wait for success", "等待成功完成"),
      variable: t("Variable condition", "条件由变量决定"), invalid: t("Check condition", "请检查条件"),
    };
    if (service.profiles.length) box.append(node("p", t("Profiles: ", "配置：") + service.profiles.join(", "), "muted"));
    if (service.dependencies.length) box.append(node("h3", t("Depends on", "依赖")));
    for (const dep of service.dependencies) {
      const target = stack.services.find(s => s.name === dep.name);
      const row = node("div", undefined, "detail");
      const state = target ? waits[dep.wait] || dep.wait : dep.inactive ?
        t("Inactive profile", "配置未启用") : t("Not defined here", "此处未定义");
      const qualifier = dep.invalidRequired ? t("Check required · ", "检查 required · ") :
        dep.required === null ? t("Variable requirement · ", "是否必需由变量决定 · ") :
        dep.required ? "" : t("Optional · ", "可选 · ");
      row.append(source(dep.name, target?.at || dep.inactive || dep.at, dep.name), node("span", qualifier + state, "meta"));
      box.append(row);
    }
    if (service.resources.length) box.append(node("h3", t("Resources", "资源")));
    const kinds = {
      volumes: t("Volume", "卷"), networks: t("Network", "网络"),
      configs: t("Config", "配置文件"), secrets: t("Secret", "密钥"),
    };
    for (const resource of service.resources) {
      const row = node("div", undefined, "detail");
      const type = kinds[resource.section] + (resource.declared ? "" : t(" · Reference", " · 引用"));
      row.append(source(resource.name, resource.at, resource.name), node("span", type, "meta"));
      box.append(row);
    }
    const callers = stack.services.filter(s => s.dependencies.some(d => d.name === service.name));
    if (callers.length) {
      box.append(node("h3", t("Used by", "被以下服务依赖")));
      const links = node("div", undefined, "refs");
      for (const caller of callers) links.append(source(caller.name, caller.at, caller.name));
      box.append(links);
    }
    if (service.ports.length) box.append(node("h3", t("Host → Container", "主机 → 容器")));
    for (const p of service.ports) {
      const row = node("div", undefined, "detail");
      row.append(source(mapping(p), p.at, `${service.name} ${mapping(p)}`));
      if (p.ip) row.append(node("span", p.ip, "meta"));
      box.append(row);
    }
    if (service.hostNetwork) box.append(node("p", t("Uses host networking", "使用主机网络"), "muted"));
    if (!box.childNodes.length) box.append(node("p", t("No dependencies or port mappings.", "没有依赖或端口映射。"), "muted"));
    return box;
  }
  function serviceRow(service) {
    const { name, at, ports } = service;
    const wrapper = node("div", undefined, "service");
    const row = node("div", undefined, "row");
    const toggle = button(undefined, "expand", () => {
      const show = !expanded.has(name);
      if (show) expanded.add(name);
      else expanded.delete(name);
      toggle.setAttribute("aria-expanded", String(show));
      if (show) wrapper.append(details(service));
      else wrapper.lastElementChild.remove();
    });
    toggle.setAttribute("aria-expanded", String(expanded.has(name)));
    toggle.title = t(`${name} details`, `${name} 详情`);
    toggle.setAttribute("aria-keyshortcuts", "Shift+Enter");
    toggle.addEventListener("keydown", event => {
      if (event.altKey || event.ctrlKey || event.metaKey) return;
      if (event.shiftKey && event.key === "Enter") {
        event.preventDefault();
        open(at);
      } else if (event.key === "ArrowRight" || event.key === "ArrowLeft") {
        event.preventDefault();
        if (expanded.has(name) !== (event.key === "ArrowRight")) toggle.click();
      }
    });
    toggle.append(icon("chevron"), icon("service-icon"), node("span", name, "name"));
    const first = ports.find(p => p.host);
    if (first) toggle.append(node("span", `:${first.host}${ports.length > 1 ? ` +${ports.length - 1}` : ""}`, "meta"));
    toggle.append(node("span", t("details", "详情"), "sr-only"));
    row.append(toggle);
    if (stack.issues.some(i => related(i, name))) row.append(issueButton(name));
    row.append(source(`L${at.line}`, at, name, "line"));
    wrapper.append(row);
    if (expanded.has(name)) wrapper.append(details(service));
    return wrapper;
  }
  function services(rows) {
    rows.sort((a, b) => (a.level ?? Infinity) - (b.level ?? Infinity) || collator.compare(a.name, b.name));
    let prev;
    for (const s of rows) {
      if (prev !== s.level) {
        const group = s.level === null ? t("Order unresolved", "顺序待定") :
          s.level === 1 ? t("Starts first", "首先启动") : t(`Step ${s.level}`, `第 ${s.level} 步`);
        panel.append(node("h2", group, "group"));
        prev = s.level;
      }
      panel.append(serviceRow(s));
    }
  }
  const cell = text => node("span", text, "port-cell");
  const direction = () => node("span", "→", "direction");
  function ports(rows) {
    const head = node("h2", undefined, "port-head");
    head.append(cell(t("Host", "主机")), direction(), cell(t("Container", "容器")));
    panel.append(head);
    const sortKey = p => p.host ? parseInt(p.host, 10) : 65536;
    rows.sort((a, b) => sortKey(a.port) - sortKey(b.port) || collator.compare(a.name, b.name));
    for (const { port: p, name } of rows) {
      const row = button(undefined, "port-row", () => open(p.at));
      const from = cell(), to = cell();
      const sameMapping = at => at.line === p.at.line && at.column === p.at.column;
      const conflict = stack.issues.some(i => ["host-port", "invalid-port", "host-network-ports"].includes(i.code)
        && ((i.service === name && (sameMapping(i.at) || i.code === "host-network-ports"))
          || (i.other?.name === name && sameMapping(i.other.at))));
      const number = node("span", portName(p), "number");
      if (conflict) number.append(icon("warning"));
      from.append(number);
      if (p.target) {
        from.append(node("span", p.pool ? t("One free port", "一个可用端口") : p.ip || t("All interfaces", "所有网络接口"), "port-sub"));
        to.append(node("span", `${p.target}/${p.protocol}`, "target"));
      }
      to.append(node("span", name, p.target ? "port-sub" : "name"));
      row.append(from, direction(), to);
      const detail = `${name} ${mapping(p)}`;
      row.title = t(`Open ${detail} at line ${p.at.line}`, `打开 ${detail}，第 ${p.at.line} 行`);
      row.append(node("span", t(`Open line ${p.at.line}`, `打开第 ${p.at.line} 行`) +
        (conflict ? t(" · Check port", " · 检查端口") : ""), "sr-only"));
      panel.append(row);
    }
  }
  function issueTitles() {
    return {
      "host-port": t("Host port conflict", "主机端口冲突"),
      "missing-service": t("Unknown service", "未知服务"),
      "inactive-service": t("Inactive dependency", "未启用的依赖"),
      "dependency-cycle": t("Dependency cycle", "循环依赖"),
      "missing-resource": t("Missing declaration", "缺少声明"),
      "container-name": t("Duplicate container name", "容器名称重复"),
      "invalid-port": t("Invalid port mapping", "无效的端口映射"),
      "invalid-condition": t("Check dependency condition", "检查依赖条件"),
      "invalid-required": t("Invalid dependency requirement", "依赖的 required 值无效"),
      "duplicate-dependency": t("Duplicate dependency", "依赖重复"),
      "host-network-ports": t("Ports in host mode", "主机模式下的端口"),
      "network-mode": t("Conflicting network settings", "网络设置冲突"),
      "healthcheck-disabled": t("Health check disabled", "健康检查已禁用"),
    };
  }
  function issues(rows, titles) {
    for (const issue of rows) {
      const item = node("section", undefined, "issue");
      const heading = node("h3", titles[issue.code] || issue.service);
      heading.prepend(icon("warning"));
      const refs = node("div", undefined, "refs");
      const sameLine = issue.other?.name === issue.service && issue.at.line === issue.other.at.line &&
        issue.at.column !== issue.other.at.column;
      const ref = (name, at) => {
        const text = `${name}:${at.line}${sameLine ? `:${at.column}` : ""}`;
        const link = source(text, at, name);
        if (sameLine) label(link, t(`Open ${text}`, `打开 ${text}`));
        return link;
      };
      refs.append(ref(issue.service, issue.at));
      if (issue.other) refs.append(ref(issue.other.name, issue.other.at));
      item.append(heading, node("p", issue.message), refs);
      panel.append(item);
    }
    if (!stack.partial && !stack.profile && rows.some(i =>
      ["host-port", "missing-service", "missing-resource", "invalid-condition"].includes(i.code))) {
      panel.append(node("p", t("Open a line, then choose Show Context Actions to see available fixes.",
        "点击行号跳转到编辑器，选择「显示上下文操作」查看可用的修复。"), "hint"));
    }
  }
  function clearSearch() {
    query.value = "";
    issueService = undefined;
    panel.parentElement.scrollTop = 0;
    render();
    query.focus();
  }
  function render() {
    if (!stack) return;
    panel.replaceChildren();
    const q = query.value.trim().toLowerCase();
    const match = (...values) => values.some(v => v?.toLowerCase().includes(q));
    const number = /^\d{1,5}$/.test(q) ? Number(q) : NaN;
    const inRange = value => {
      if (!Number.isFinite(number) || !value?.includes("-")) return false;
      const [start, end] = value.split("-").map(Number);
      return number >= start && number <= end;
    };
    const found = (p, name) => match(name, mapping(p), p.ip) || inRange(p.host) || inRange(p.target);
    const allPorts = stack.services.flatMap(s => s.ports.map(port => ({ name: s.name, port })));
    const titles = issueTitles();
    const filtered = {
      services: stack.services.filter(s => match(s.name) || s.ports.some(p => found(p, s.name)) ||
        s.resources.some(r => match(r.name))),
      ports: allPorts.filter(p => found(p.port, p.name)),
      issues: stack.issues.filter(i => issueService ? related(i, issueService) :
        match(titles[i.code], i.service, i.message, i.other?.name)),
    };
    const rows = filtered[mode];
    if (stack.partial) panel.append(node("p", t("Single file. References from other files aren’t checked.", "仅分析当前文件，不检查来自其他文件的引用。"), "hint"));
    if (stack.dynamic || allPorts.some(({ port }) => port.variable)) {
      panel.append(node("p", t("Values from environment variables are skipped.", "跳过环境变量中的值。"), "hint"));
    }
    if (stack.limited) panel.append(node("p", t("Showing the first 100 issues.", "仅显示前 100 个问题。"), "hint"));
    if (page.capped) panel.append(node("p", t("File search reached its limit of 256 matches.", "文件搜索已达到 256 项的上限。"), "hint"));
    if (rows.length) {
      ({ services, ports, issues })[mode](rows, titles);
    } else if (q) {
      empty(t("No matches", "无匹配项"), t("Try a different search or profile.", "请尝试其他关键词或配置。"),
        t("Clear search", "清除搜索"), clearSearch);
    } else if (!stack.services.length) {
      empty(t("No active services", "没有已启用的服务"), t("These services require a profile.", "这些服务需要启用配置。"),
        t("Show all profiles", "显示所有配置"), () => request("profile", { profile: "*" }));
    } else if (mode === "issues") {
      empty(t("No issues found", "未发现问题"), t("Checked the selected file and profiles. Ports in use by other processes aren’t checked.", "已检查所选文件和配置。不会检查其他进程占用的端口。"));
    } else {
      empty(t("No port mappings", "没有端口映射"), t("This view lists ports declared under ports in the active services.", "此处显示已启用服务在 ports 下声明的端口。"));
    }
    const count = stack.services.length;
    const scope = t(`${count} of ${stack.total} ${stack.total === 1 ? "service" : "services"}`, `已启用 ${count}/${stack.total} 个服务`);
    const summary = q ? t(`${rows.length} ${rows.length === 1 ? "match" : "matches"}`, `${rows.length} 个匹配项`) : scope;
    $("status").textContent = `${summary} · ${t("From YAML", "来自 YAML")}`;
  }
  function receive(next) {
    if (next.show) return request("refresh");
    clearTimeout(pending);
    pending = undefined;
    file.disabled = profile.disabled = false;
    panel.removeAttribute("aria-busy");
    zh = Boolean(next.zh);
    document.documentElement.lang = zh ? "zh-CN" : "en";
    label($("refresh"), t("Refresh", "刷新"));
    label($("open"), t("Open YAML", "打开 YAML"));
    if (next.opened) return;
    if (next.error) {
      const errors = {
        changed: t("The file changed. Refresh before opening a line.", "文件已更改。请刷新后再定位。"),
        stale: t("This result is out of date. Refresh to continue.", "结果已过期。请刷新后继续。"),
        project: t("Open a project, then refresh.", "请打开项目后刷新。"),
        read: t("Couldn’t read this project. Check project access and refresh.", "无法读取项目。请检查访问权限后刷新。"),
      };
      notice(errors[next.error]);
      if (page && (next.error === "changed" || next.error === "stale")) {
        file.value = String(page.file);
        if (stack) profile.value = stack.profile;
        const retry = button(t("Refresh results", "刷新结果"), "text-button", () => {
          $("refresh").focus();
          request("refresh");
        });
        $("notice").append(" ", retry);
        return;
      }
    }
    notice(next.error ? $("notice").textContent : "");
    const changed = page?.files?.[page.file] !== next.files?.[next.file];
    if (changed) {
      expanded.clear();
      query.value = "";
      issueService = undefined;
      mode = "services";
    }
    page = next;
    stack = next.stack;
    panel.replaceChildren();
    panel.removeAttribute("aria-labelledby");
    panel.removeAttribute("role");
    file.hidden = !page.files?.length;
    $("heading").hidden = !file.hidden;
    $("open").hidden = file.hidden || page.problem === "unreadable";
    $("controls").hidden = $("status").hidden = !stack;
    if (page.error) return;
    if (file.hidden) {
      empty(t("No Compose files found", "未找到 Compose 文件"),
        t("Add compose.yaml or docker-compose.yml to the project, then refresh.", "在项目中添加 compose.yaml 或 docker-compose.yml 后刷新。"));
      return;
    }
    file.replaceChildren(...page.files.map((name, i) => new Option(name, String(i))));
    file.value = String(page.file);
    label(file, t("Compose file", "Compose 文件"));
    file.title = page.files[page.file];
    if (!stack) {
      const hints = {
        unreadable: t("Check that the file is available and saved as UTF-8.", "请确认文件可用且编码为 UTF-8。"),
        limit: t("The file exceeds 192 KiB or the analysis limits. Try a smaller file.", "文件超过 192 KiB 或分析上限。请尝试较小的文件。"),
        invalid: t(`Check YAML near line ${page.line} for syntax errors or duplicate keys.`, `检查第 ${page.line} 行附近的语法或重复键。`),
        multiple: t("Use one YAML document per file.", "每个文件仅支持一个 YAML 文档。"),
        noServices: t("Define at least one service under services.", "请在 services 下定义至少一个服务。"),
      };
      empty(t("Can’t analyze this file", "无法分析此文件"), hints[page.problem],
        $("open").hidden ? null : t("Open YAML", "打开 YAML"), () => open({ id: 0 }));
      return;
    }
    panel.setAttribute("role", "tabpanel");
    const labels = [t("Services", "服务"), t("Ports", "端口"), t("Issues", "问题")];
    tabs.forEach((tab, i) => tab.textContent = labels[i]);
    $("issues").append(node("span", `${stack.issues.length}${stack.limited ? "+" : ""}`, "count"));
    label(document.querySelector("[role=tablist]"), t("Compose views", "Compose 视图"));
    profile.hidden = !stack.profiles.length && !stack.variableProfile;
    label(profile, t("Compose profile", "Compose 配置"));
    profile.replaceChildren(new Option(t("Default", "默认"), ""), new Option(t("All profiles", "所有配置"), "*"),
      ...stack.profiles.map(p => new Option(p, p)));
    profile.value = stack.profile;
    select(mode);
  }
  tabs.forEach((tab, i) => {
    tab.addEventListener("click", () => select(tab.id));
    tab.addEventListener("keydown", event => {
      const next = { ArrowLeft: (i + 2) % 3, ArrowRight: (i + 1) % 3, Home: 0, End: 2 }[event.key];
      if (next === undefined) return;
      event.preventDefault();
      select(tabs[next].id, true);
    });
  });
  query.addEventListener("input", () => {
    issueService = undefined;
    panel.parentElement.scrollTop = 0;
    render();
  });
  document.addEventListener("keydown", event => {
    if (!stack || event.isComposing || event.altKey) return;
    const modifier = event.ctrlKey || event.metaKey;
    if ((modifier && !event.shiftKey && event.key.toLowerCase() === "f") ||
        (!modifier && event.key === "/" && event.target !== query)) {
      event.preventDefault();
      query.focus();
      query.select();
      return;
    }
    if (modifier || event.shiftKey) return;
    if (event.key === "Escape" && query.value && !event.target.matches("select")) {
      event.preventDefault();
      clearSearch();
      return;
    }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      const entries = [...panel.querySelectorAll(".expand, .port-row, .issue .source")];
      const index = entries.indexOf(event.target);
      if (!entries.length || (index === -1 && event.target !== query)) return;
      event.preventDefault();
      if (event.key === "ArrowDown") entries[index + 1]?.focus();
      else if (index === 0) query.focus();
      else entries.at(index === -1 ? -1 : index - 1).focus();
    }
  });
  $("open").addEventListener("click", () => open({ id: 0 }));
  $("refresh").addEventListener("click", () => request("refresh"));
  profile.addEventListener("change", () => request("profile", { profile: profile.value }));
  file.addEventListener("change", () => request("file", { index: Number(file.value) }));
  window.openidea.onMessage(text => receive(JSON.parse(text)));
  request("refresh");
})();
