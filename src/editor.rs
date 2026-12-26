use crate::{
    checks, chinese,
    compose::{DependencyProblem, Reference, Stack, filename},
    ports, yaml,
};
use openidea_plugin::{
    Position, Range, TextEdit,
    hover::Hover,
    language_features::Highlight,
    providers::{CodeAction, CompletionItem, CompletionKind, Document},
    text,
};

/// Display only validated identifiers and parsed port fields. In particular,
/// never copy environment values, build args or raw YAML into a Markdown hover.
pub fn hover(stack: &Stack, at: Position, zh: bool) -> Option<Hover> {
    let Some((symbol, definition)) = stack.symbol(at) else {
        return port_hover(stack, at, zh);
    };
    let line = definition.start.line + 1;
    let mut rows = vec![format!(
        "**Compose · {}** `{}` · L{line}",
        symbol.section, symbol.name
    )];
    let mut details = |label: &str, values: Vec<String>| {
        if values.is_empty() {
            return;
        }
        let items = values
            .iter()
            .take(6)
            .map(|v| format!("`{v}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let tail = if values.len() > 6 {
            format!(" +{}", values.len() - 6)
        } else {
            String::new()
        };
        rows.push(format!("{label}: {items}{tail}"));
    };
    if symbol.section == "services" {
        let service = &stack.services[symbol.name];
        details(
            if zh { "依赖" } else { "Depends on" },
            service
                .dependencies
                .iter()
                .map(|d| d.name.clone())
                .collect(),
        );
        details(
            if zh { "配置" } else { "Profiles" },
            service.profiles.clone(),
        );
        let published = service
            .ports
            .iter()
            .filter_map(|p| p.binding.as_ref().ok().map(|b| mapping(b, zh)))
            .collect();
        details(if zh { "端口" } else { "Ports" }, published);
    }
    let used_by = stack
        .services
        .iter()
        .filter(|(_, s)| s.references().any(|r| r.matches(symbol)))
        .map(|(name, _)| name.clone())
        .collect();
    details(
        if zh {
            "引用此项的服务"
        } else {
            "Used by"
        },
        used_by,
    );
    Some(Hover::new(rows.join("\n\n")).range(symbol.range))
}

fn mapping(b: &ports::Binding, zh: bool) -> String {
    let address = match b.ip {
        Some(ip) if ip.is_ipv6() => format!("[{ip}]:"),
        Some(ip) => format!("{ip}:"),
        None => String::new(),
    };
    let host = b
        .published
        .map(|p| p.to_string())
        .unwrap_or_else(|| if zh { "自动" } else { "auto" }.into());
    format!("{address}{host} → {}/{}", b.target, b.protocol)
}

fn port_at(stack: &Stack, at: Position) -> Option<(&str, Range, &ports::Binding)> {
    for (name, service) in &stack.services {
        for port in &service.ports {
            if port.range.start <= at && at < port.range.end {
                return Some((name, port.range, port.binding.as_ref().ok()?));
            }
        }
    }
    None
}

// Inspect the selected mapping in both directions. Diagnostics only point
// from a later mapping to its first conflict and are capped at 100.
fn conflicts<'a>(stack: &'a Stack, owner: &str, binding: &ports::Binding) -> Vec<(&'a str, Range)> {
    let mut found = vec![];
    let active = |s: &crate::compose::Service| s.active("") && !s.host_network;
    if active(&stack.services[owner]) && binding.published.is_some() && !binding.pool() {
        for (name, service) in &stack.services {
            if !active(service) {
                continue;
            }
            for other in &service.ports {
                let Ok(b) = &other.binding else { continue };
                if (name != owner || b != binding) && binding.overlaps(b).is_some() {
                    found.push((name.as_str(), other.range));
                }
            }
        }
    }
    found.sort_by_key(|(_, r)| *r);
    found
}

fn port_hover(stack: &Stack, at: Position, zh: bool) -> Option<Hover> {
    let (name, range, binding) = port_at(stack, at)?;
    let label = if zh {
        "主机 → 容器"
    } else {
        "Host → Container"
    };
    let mut info = format!("**{label}** · `{name}`\n\n`{}`", mapping(binding, zh));
    if stack.services[name].host_network {
        info.push_str(if zh {
            "\n\n主机网络模式下无需端口映射。"
        } else {
            "\n\nHost networking bypasses port mappings."
        });
    } else if binding.pool() {
        info.push_str(if zh {
            "\n\n启动时从此范围中分配一个主机端口。"
        } else {
            "\n\nDocker assigns one host port from this range at startup."
        });
    } else {
        let others = conflicts(stack, name, binding);
        if !others.is_empty() {
            info.push_str(if zh {
                "\n\n主机端口冲突："
            } else {
                "\n\nHost port conflict with "
            });
            let links = others
                .iter()
                .take(6)
                .map(|(other, r)| format!("`{other}` · L{}", r.start.line + 1))
                .collect::<Vec<_>>();
            info.push_str(&links.join(", "));
            if others.len() > links.len() {
                info.push_str(&format!(" +{}", others.len() - links.len()));
            }
        }
    }
    Some(Hover::new(info).range(range))
}

pub fn port_highlights(stack: &Stack, at: Position) -> Vec<Highlight> {
    let Some((name, range, binding)) = port_at(stack, at) else {
        return vec![];
    };
    let mut ranges: std::collections::BTreeSet<_> = conflicts(stack, name, binding)
        .into_iter()
        .map(|(_, r)| r)
        .collect();
    if ranges.is_empty() {
        return vec![];
    }
    ranges.insert(range);
    ranges
        .into_iter()
        .map(|range| Highlight {
            range,
            kind: "text".into(),
        })
        .collect()
}

const CONDITIONS: [(&str, &str, &str); 3] = [
    (
        "service_started",
        "Wait for the service to start",
        "等待服务启动",
    ),
    (
        "service_healthy",
        "Wait for the health check to pass",
        "等待健康检查通过",
    ),
    (
        "service_completed_successfully",
        "Wait for the service to exit successfully",
        "等待服务成功退出",
    ),
];

fn choices(range: Range, options: &[(&str, &str, &str)]) -> Vec<CompletionItem> {
    let zh = chinese();
    options
        .iter()
        .map(|&(name, en, cn)| {
            let mut item = CompletionItem::new(name, CompletionKind::Value);
            item.replace = Some(range);
            item.detail = Some(if zh { cn } else { en }.into());
            item
        })
        .collect()
}

// The IDE combines providers without deduplicating items with different
// insertion functions. Defer ordinary references to its Compose extension.
// It filters on the *whole* word, so retain our mid-word typo corrections.
fn native_reference(before: &str, inline_lists: bool) -> bool {
    let prefix = before.rsplit('\n').next().unwrap_or("").trim();
    match prefix {
        "" | "-" | "source:" | "- source:" => true,
        "- '" | "- \"" => inline_lists,
        _ if inline_lists => prefix.split_once(':').is_some_and(|(key, rest)| {
            !key.contains(['{', '['])
                && rest.trim_start().starts_with('[')
                && !rest.contains(['{', '}', ']'])
        }),
        _ => false,
    }
}

/// Substitute a valid name at the caret so even an empty list item has a
/// precise position. The YAML model decides whether this is a reference.
pub fn complete(
    doc: &Document,
    at: Position,
    native_inline_lists: bool,
) -> Option<Vec<CompletionItem>> {
    filename(&doc.path)?;
    if doc.text.len() > yaml::MAX_BYTES {
        return None;
    }
    const MARK: &str = "__compose_cursor__";
    let caret = text::offset(&doc.text, at)?;
    let word = |c: char| c.is_ascii_alphanumeric() || "._-".contains(c);
    let from = doc.text[..caret].trim_end_matches(word).len();
    let to = doc.text.len() - doc.text[caret..].trim_start_matches(word).len();
    let range = Range::new(
        text::position(&doc.text, from),
        text::position(&doc.text, to),
    );
    let mut input = doc.text.clone();
    input.replace_range(from..to, MARK);
    let stack = Stack::read(&doc.path, &input).ok()?;
    let native = caret == to && native_reference(&doc.text[..from], native_inline_lists);
    let lines = native.then(|| doc.text.lines().collect::<Vec<_>>());
    let item = |name: &str, section: &str, declaration: Range| {
        // Flow mappings such as `volumes: {data: {}}` are not indexed by
        // the workbench, even when the use is a normal block-style list.
        if let Some(line) = lines
            .as_ref()
            .and_then(|v| v.get(declaration.start.line as usize))
        {
            let indent = line.len() - line.trim_start().len();
            let quote = usize::from(line.trim_start().starts_with(['\'', '"']));
            if indent > 0 && indent + quote == declaration.start.character as usize {
                return None;
            }
        }
        let mut i = CompletionItem::new(name, CompletionKind::Reference);
        i.replace = Some(range);
        i.detail = Some(format!("Compose · {section}"));
        Some(i)
    };
    for (owner, service) in &stack.services {
        for dep in &service.dependencies {
            match dep.problem {
                Some(DependencyProblem::Condition { range: r, .. }) if r.start == range.start => {
                    let mut options = choices(range, &CONDITIONS);
                    if stack
                        .services
                        .get(&dep.name)
                        .is_some_and(|s| s.health_disabled)
                    {
                        options.retain(|option| option.label != "service_healthy");
                    }
                    return Some(options);
                }
                Some(DependencyProblem::Required(r)) if r.start == range.start => {
                    return Some(choices(
                        range,
                        &[
                            ("true", "Require this dependency", "必须启用此依赖"),
                            ("false", "Allow an inactive dependency", "允许此依赖未启用"),
                        ],
                    ));
                }
                _ => {}
            }
        }
        if service
            .dependencies
            .iter()
            .any(|d| d.name == MARK && d.range.start == range.start)
        {
            let blocked = stack.would_cycle(owner);
            return Some(
                stack
                    .services
                    .keys()
                    .filter(|s| {
                        !blocked.contains(s.as_str())
                            && !service.dependencies.iter().any(|d| &d.name == *s)
                    })
                    .filter_map(|s| item(s, "services", stack.services[s].range))
                    .collect(),
            );
        }
        if let Some(r) = service
            .resources
            .iter()
            .find(|r| r.name == MARK && r.range.start == range.start)
        {
            return Some(
                stack
                    .resources
                    .get(r.section)?
                    .iter()
                    .filter_map(|(name, &decl)| item(name, r.section, decl))
                    .take(256)
                    .collect(),
            );
        }
    }
    None
}

pub fn fix(doc: &Document, selection: Range) -> Option<CodeAction> {
    let stack = Stack::read(&doc.path, &doc.text).ok()?;
    if stack.partial {
        return None;
    }
    let at = |r: Range| r.start <= selection.start && selection.end <= r.end;
    let review = checks::review(&stack, "", false);
    for issue in &review.issues {
        match issue.code {
            "host-port" => {
                if at(issue.range) {
                    return port_fix(doc, &stack, &issue.owner, issue.range);
                }
                if let Some((other, range)) = &issue.other
                    && at(*range)
                {
                    return port_fix(doc, &stack, other, *range);
                }
            }
            "missing-service" | "missing-resource" if at(issue.range) => {
                let reference = stack.services[&issue.owner]
                    .references()
                    .find(|r| r.range == issue.range)?;
                return reference_fix(doc, &stack, &review, &issue.owner, reference);
            }
            "invalid-condition" if at(issue.range) => {
                let dep = stack.services[&issue.owner].dependencies.iter().find(|dep| {
                    matches!(dep.problem, Some(DependencyProblem::Condition { range, anchored: false }) if range == issue.range)
                })?;
                let target = stack.services.get(&dep.name)?;
                let raw = doc.text.get(
                    text::offset(&doc.text, issue.range.start)?
                        ..text::offset(&doc.text, issue.range.end)?,
                )?;
                if !raw.bytes().all(|b| b.is_ascii_alphabetic() || b == b'_') || !target.active("")
                {
                    return None;
                }
                let &(name, _, _) = CONDITIONS.iter().find(|(s, _, _)| {
                    s.strip_prefix("service_") == Some(raw) || one_typo(s, raw)
                })?;
                if name == "service_healthy" && target.health_disabled {
                    return None;
                }
                let title = if chinese() {
                    format!("将 {} 的 condition 改为 {name}", dep.name)
                } else {
                    format!("Set {} condition to {name}", dep.name)
                };
                return Some(action(doc, title, issue.range, name.into()));
            }
            _ => {}
        }
    }
    None
}

fn port_fix(doc: &Document, stack: &Stack, owner: &str, mapping: Range) -> Option<CodeAction> {
    let port = stack.services[owner]
        .ports
        .iter()
        .find(|p| p.range == mapping)?;
    let (old, range) = port.host_literal(&doc.text)?;
    let used = stack
        .services
        .values()
        .flat_map(|s| &s.ports)
        .filter_map(|p| p.declared_host);
    let new = ports::next_unlisted(old, used)?;
    let title = if chinese() {
        format!("将 {owner} 的主机端口从 {old} 改为 {new}")
    } else {
        format!("Change {owner} host port from {old} to {new}")
    };
    Some(action(doc, title, range, new.to_string()))
}

// Compose identifiers are ASCII. Allow a single substitution, insertion,
// deletion or adjacent transposition; a tie never gets a quick fix.
fn one_typo(a: &str, b: &str) -> bool {
    let (a, b) = if a.len() <= b.len() {
        (a.as_bytes(), b.as_bytes())
    } else {
        (b.as_bytes(), a.as_bytes())
    };
    if a.len() < 3 || b.len() - a.len() > 1 {
        return false;
    }
    let i = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    if a.len() < b.len() {
        return a[i..] == b[i + 1..];
    }
    i < a.len()
        && (a[i + 1..] == b[i + 1..]
            || (i + 1 < a.len()
                && a[i] == b[i + 1]
                && a[i + 1] == b[i]
                && a[i + 2..] == b[i + 2..]))
}

fn reference_fix(
    doc: &Document,
    stack: &Stack,
    review: &checks::Review,
    owner: &str,
    r: Reference<'_>,
) -> Option<CodeAction> {
    let raw = doc
        .text
        .get(text::offset(&doc.text, r.range.start)?..text::offset(&doc.text, r.range.end)?)?;
    if r.anchored || raw != r.name {
        return None;
    }
    fn unique<'a>(names: impl Iterator<Item = &'a String>, typo: &str) -> Option<&'a String> {
        let mut choices = names.filter(|s| one_typo(s, typo));
        let name = choices.next()?;
        choices.next().is_none().then_some(name)
    }
    let new = if r.section == "services" {
        let new = unique(stack.services.keys(), r.name)?;
        // Inactive names count toward ambiguity, but only offer resolved
        // targets that are safe even with other profiles enabled.
        review.levels.get(new)?.as_ref()?;
        if stack.would_cycle(owner).contains(new.as_str())
            || (stack.services[new].health_disabled
                && stack.services[owner]
                    .dependencies
                    .iter()
                    .any(|dep| dep.range == r.range && dep.wait == "healthy"))
        {
            return None;
        }
        new
    } else {
        let names = stack.resources.get(r.section);
        if !names.is_some_and(|m| m.keys().any(|s| one_typo(s, r.name))) {
            return declare_resource(doc, stack, owner, r);
        }
        unique(names?.keys(), r.name)?
    };
    if stack.services[owner]
        .references()
        .any(|existing| existing.section == r.section && existing.name == new)
    {
        return None;
    }
    let title = if chinese() {
        format!("将 {} 改为 {new}（{}）", r.name, r.section)
    } else {
        format!("Change {} to {new} ({})", r.name, r.section)
    };
    Some(action(doc, title, r.range, new.clone()))
}

// Declare only resources that can use Compose defaults. Secrets and configs
// need a source, and an ambiguous spelling must never create a new resource.
fn declare_resource(
    doc: &Document,
    stack: &Stack,
    owner: &str,
    r: Reference<'_>,
) -> Option<CodeAction> {
    let name = r.name;
    let section = r.section;
    let title = match (section, chinese()) {
        ("volumes", false) => format!("Declare volume {name}"),
        ("volumes", true) => format!("声明命名卷 {name}"),
        ("networks", false) if stack.services[owner].network_mode.is_none() => {
            format!("Declare network {name}")
        }
        ("networks", true) if stack.services[owner].network_mode.is_none() => {
            format!("声明网络 {name}")
        }
        _ => return None,
    };
    if !name.as_bytes().first()?.is_ascii_alphabetic()
        || matches!(
            name.to_ascii_lowercase().as_str(),
            "true" | "false" | "null" | "on" | "off" | "yes" | "no"
        )
    {
        return None;
    }
    let text = &doc.text;
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let (offset, insert) = if let Some(declared) = stack.resources.get(section) {
        // Insert just below a plain block header. Keep any comment attached
        // to the original first entry and leave flow maps and anchors alone.
        let first = declared.values().min()?.start;
        let line = text.lines().nth(first.line as usize)?;
        let indent = &line[..line.len() - line.trim_start_matches(' ').len()];
        let before = text::offset(text, Position::new(first.line, 0))?;
        let (row, header) = text[..before]
            .lines()
            .enumerate()
            .filter(|(_, s)| !s.trim().is_empty() && !s.trim_start().starts_with('#'))
            .last()?;
        if indent.is_empty()
            || header
                .trim_start_matches('\u{feff}')
                .split('#')
                .next()?
                .trim_end()
                != format!("{section}:")
        {
            return None;
        }
        let offset = text::offset(text, Position::new(row as u32 + 1, 0))?;
        (offset, format!("{indent}{name}: {{}}{nl}"))
    } else {
        let block = format!("{section}:{nl}  {name}: {{}}");
        let insert = if text.ends_with('\n') {
            format!("{block}{nl}")
        } else {
            format!("{nl}{block}")
        };
        (text.len(), insert)
    };
    // Validate the actual proposed document, including YAML terminators,
    // duplicate keys, merged mappings and analysis limits, before offering it.
    let mut updated = text.clone();
    updated.insert_str(offset, &insert);
    let checked = Stack::read(&doc.path, &updated).ok()?;
    checked.resources.get(section)?.get(name)?;
    let at = text::position(text, offset);
    Some(action(doc, title, Range::new(at, at), insert))
}

fn action(doc: &Document, title: String, range: Range, text: String) -> CodeAction {
    CodeAction {
        title,
        kind: Some("quickfix".into()),
        preferred: false,
        edits: vec![(doc.path.clone(), vec![TextEdit { range, text }])],
        data: None,
    }
}
