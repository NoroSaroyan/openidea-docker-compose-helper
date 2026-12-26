use crate::ports::Port;
use crate::yaml::{self, Error, Node};
use openidea_plugin::{Position, Range};
use std::collections::{BTreeMap, BTreeSet};

/// Never interpret unrelated YAML as a Compose application. A named variant
/// may be an override whose missing references are supplied by another file.
pub fn filename(path: &str) -> Option<bool> {
    let name = path.rsplit(['/', '\\']).next()?;
    let base = name
        .strip_suffix(".yaml")
        .or_else(|| name.strip_suffix(".yml"))?;
    let stem = base.strip_prefix("docker-").unwrap_or(base);
    if stem == "compose" {
        Some(true)
    } else if stem.starts_with("compose.") || stem.starts_with("compose-") {
        Some(false)
    } else {
        None
    }
}

pub struct Stack {
    pub services: BTreeMap<String, Service>,
    pub profiles: BTreeSet<String>,
    pub partial: bool,
    pub dynamic: bool,
    pub resources: BTreeMap<&'static str, BTreeMap<String, Range>>,
}

pub struct Service {
    pub range: Range,
    pub profiles: Vec<String>,
    pub variable_profile: bool,
    pub dependencies: Vec<Dependency>,
    pub unresolved_dependency: bool,
    pub ports: Vec<Port>,
    pub container: Option<(String, Range)>,
    pub health_disabled: bool,
    pub network_mode: Option<Range>,
    pub host_network: bool,
    pub has_networks: bool,
    pub resources: Vec<Resource>,
}

pub struct Dependency {
    pub name: String,
    pub range: Range,
    pub anchored: bool,
    pub required: Option<bool>,
    pub wait: &'static str,
    pub problem: Option<DependencyProblem>,
}

#[derive(Clone, Copy)]
pub enum DependencyProblem {
    MissingCondition,
    Condition { range: Range, anchored: bool },
    Required(Range),
    Duplicate(Range),
}

pub struct Resource {
    pub section: &'static str,
    pub name: String,
    pub range: Range,
    pub anchored: bool,
}

#[derive(Clone, Copy)]
pub struct Reference<'a> {
    pub section: &'static str,
    pub name: &'a str,
    pub range: Range,
    pub anchored: bool,
}

impl Reference<'_> {
    pub fn matches(self, other: Reference<'_>) -> bool {
        self.section == other.section && self.name == other.name
    }
}

const SECTIONS: [&str; 4] = ["volumes", "networks", "configs", "secrets"];

fn identifier(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 128
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}

fn reference(value: &Node, name: &str) -> Range {
    let mut range = value.range;
    if let Some(text) = value.text() {
        let skip = if text.strip_prefix("service:") == Some(name) {
            8
        } else {
            0
        };
        range.start.character = (range.start.character + skip).min(range.end.character);
        range.end.character = (range.start.character + name.len() as u32).min(range.end.character);
    }
    range
}

impl Stack {
    pub fn read(path: &str, text: &str) -> Result<Self, Error> {
        let canonical = filename(path).ok_or(Error::NoServices)?;
        let doc = yaml::parse(text)?;
        let services = doc
            .get("services")
            .filter(|s| !s.entries().is_empty())
            .ok_or(Error::NoServices)?;
        if services.entries().len() > 256 {
            return Err(Error::Limit);
        }
        let mut stack = Self {
            services: BTreeMap::new(),
            profiles: BTreeSet::new(),
            partial: !canonical || doc.get("include").is_some() || doc.get("jobs").is_some(),
            dynamic: false,
            resources: BTreeMap::new(),
        };
        for section in SECTIONS {
            if let Some(items) = doc.get(section) {
                for (key, _) in items.entries() {
                    if let Some(name) = key.text().filter(|s| identifier(s)) {
                        stack
                            .resources
                            .entry(section)
                            .or_default()
                            .insert(name.to_string(), key.range);
                    }
                }
            }
        }
        let (mut ports, mut references) = (0, 0);
        for (key, value) in services.entries() {
            let Some(name) = key.text().filter(|s| identifier(s)) else {
                stack.dynamic = true;
                continue;
            };
            if !value.is_map() && value.text() != Some("") {
                return Err(Error::Invalid(key.range.start.line));
            }
            if value.get("extends").is_some() {
                stack.partial = true;
            }
            let mut service = Service::read(key.range, value, &mut stack.dynamic);
            // Compose creates a default network implicitly. An explicit
            // declaration is a real navigation target like any other network.
            service.resources.retain(|r| {
                r.section != "networks" || r.name != "default" || stack.resource(r).is_some()
            });
            stack.profiles.extend(service.profiles.iter().cloned());
            ports += service.ports.len();
            references += service.dependencies.len() + service.resources.len();
            if ports > 512 || references > 2048 || stack.profiles.len() > 128 {
                return Err(Error::Limit);
            }
            stack.services.insert(name.to_string(), service);
        }
        if stack.services.is_empty() {
            return Err(Error::NoServices);
        }
        Ok(stack)
    }

    pub fn resource(&self, item: &Resource) -> Option<Range> {
        self.resources.get(item.section)?.get(&item.name).copied()
    }

    /// Adding any of these services as a dependency could create a cycle.
    /// Include optional edges and profiles the editor is not checking today.
    pub fn would_cycle<'a>(&'a self, owner: &'a str) -> BTreeSet<&'a str> {
        let mut users = BTreeMap::<&str, Vec<&str>>::new();
        for (name, service) in &self.services {
            for dep in &service.dependencies {
                users.entry(&dep.name).or_default().push(name);
            }
        }
        let mut blocked = BTreeSet::new();
        let mut todo = vec![owner];
        while let Some(name) = todo.pop() {
            if blocked.insert(name)
                && let Some(upstream) = users.remove(name)
            {
                todo.extend(upstream);
            }
        }
        blocked
    }

    /// Resolve within a single namespace: a volume can have the same name as a service.
    pub fn symbol(&self, at: Position) -> Option<(Reference<'_>, Range)> {
        let covers = |range: Range| range.start <= at && at < range.end;
        for (name, service) in &self.services {
            if covers(service.range) {
                return Some((
                    Reference {
                        section: "services",
                        name,
                        range: service.range,
                        anchored: false,
                    },
                    service.range,
                ));
            }
            if let Some(item) = service.references().find(|r| covers(r.range)) {
                let declaration = if item.section == "services" {
                    self.services.get(item.name)?.range
                } else {
                    *self.resources.get(item.section)?.get(item.name)?
                };
                return Some((item, declaration));
            }
        }
        for (section, declarations) in &self.resources {
            for (name, &range) in declarations {
                if covers(range) {
                    return Some((
                        Reference {
                            section,
                            name,
                            range,
                            anchored: false,
                        },
                        range,
                    ));
                }
            }
        }
        None
    }

    pub fn definition(&self, at: Position) -> Option<Range> {
        let (symbol, declaration) = self.symbol(at)?;
        (symbol.range != declaration).then_some(declaration)
    }
}

impl Service {
    pub fn references(&self) -> impl Iterator<Item = Reference<'_>> {
        self.dependencies
            .iter()
            .map(|d| Reference {
                section: "services",
                name: &d.name,
                range: d.range,
                anchored: d.anchored,
            })
            .chain(self.resources.iter().map(|r| Reference {
                section: r.section,
                name: &r.name,
                range: r.range,
                anchored: r.anchored,
            }))
    }

    fn read(range: Range, node: &Node, dynamic: &mut bool) -> Self {
        let mut profiles = vec![];
        let mut variable_profile = false;
        if let Some(list) = node.get("profiles") {
            for item in list.items() {
                if let Some(s) = item.text().filter(|s| identifier(s)) {
                    profiles.push(s.to_string());
                } else {
                    variable_profile = true;
                    *dynamic = true;
                }
            }
        }
        let ports = node
            .get("ports")
            .into_iter()
            .flat_map(Node::items)
            .map(Port::parse)
            .collect();
        let container = node.get("container_name").and_then(|value| {
            let name = value.text()?;
            if name.contains('$') {
                *dynamic = true;
            }
            identifier(name).then(|| (name.to_owned(), value.range))
        });
        let health_disabled = node.get("healthcheck").is_some_and(|check| {
            check.field("disable").and_then(boolean) == Some(true)
                || check
                    .get("test")
                    .and_then(|n| n.items().first())
                    .and_then(Node::text)
                    == Some("NONE")
        });
        let mut unresolved_dependency = false;
        let dependencies = dependencies(node, &mut unresolved_dependency);
        *dynamic |= unresolved_dependency
            || dependencies.iter().any(|d| {
                d.wait == "variable"
                    || (d.required.is_none()
                        && !matches!(d.problem, Some(DependencyProblem::Required(_))))
            });
        Self {
            range,
            profiles,
            variable_profile,
            dependencies,
            unresolved_dependency,
            ports,
            container,
            health_disabled,
            network_mode: node
                .get("network_mode")
                .filter(|n| n.text().is_some_and(|s| !s.is_empty() && !s.contains('$')))
                .map(|n| n.range),
            host_network: node.field("network_mode") == Some("host"),
            has_networks: node
                .get("networks")
                .is_some_and(|n| !n.items().is_empty() || !n.entries().is_empty()),
            resources: resources(node, dynamic),
        }
    }

    pub fn active(&self, profile: &str) -> bool {
        profile == "*"
            || (self.profiles.is_empty() && !self.variable_profile)
            || self.profiles.iter().any(|p| p == profile)
    }
}

fn boolean(value: &str) -> Option<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "yes" | "on" | "y" => Some(true),
        "false" | "no" | "off" | "n" => Some(false),
        _ => None,
    }
}

fn dependencies(node: &Node, dynamic: &mut bool) -> Vec<Dependency> {
    let mut deps = vec![];
    let mut short_refs = BTreeMap::new();
    let mut add = |value: &Node, name: &str, kind, options: Option<&Node>| {
        if name.contains('$') {
            *dynamic = true;
            return;
        }
        if !identifier(name) {
            return;
        }
        let requirement = options.and_then(|n| n.get("required"));
        let required = requirement.map_or(Some(true), |n| n.text().and_then(boolean));
        let condition = options.and_then(|n| n.get("condition"));
        let wait = match condition.and_then(Node::text) {
            None if options.is_none() => kind,
            Some("service_started") => "started",
            Some("service_healthy") => "healthy",
            Some("service_completed_successfully") => "completed",
            Some(s) if s.contains('$') => "variable",
            _ => "invalid",
        };
        let range = reference(value, name);
        let problem = if kind == "started" && options.is_none() {
            let first = *short_refs.entry(name.to_owned()).or_insert(range);
            (first != range).then_some(DependencyProblem::Duplicate(first))
        } else if wait == "invalid" {
            Some(condition.map_or(DependencyProblem::MissingCondition, |n| {
                DependencyProblem::Condition {
                    range: n.range,
                    anchored: n.anchored,
                }
            }))
        } else {
            requirement
                .filter(|n| required.is_none() && !n.text().is_some_and(|s| s.contains('$')))
                .map(|n| DependencyProblem::Required(n.range))
        };
        deps.push(Dependency {
            name: name.into(),
            range,
            anchored: value.anchored,
            required,
            wait,
            problem,
        });
    };
    if let Some(list) = node.get("depends_on") {
        for value in list.items() {
            add(value, value.text().unwrap_or_default(), "started", None);
        }
        for (key, options) in list.entries() {
            add(
                key,
                key.text().unwrap_or_default(),
                "started",
                Some(options),
            );
        }
    }
    for field in ["network_mode", "ipc", "pid"] {
        if let Some(value) = node.get(field)
            && let Some(s) = value.text()
        {
            if let Some(target) = s.strip_prefix("service:") {
                add(value, target, field, None);
            } else if s.contains('$') {
                add(value, s, field, None);
            }
        }
    }
    for field in ["links", "volumes_from"] {
        for value in node.get(field).into_iter().flat_map(Node::items) {
            let Some(s) = value.text() else { continue };
            if field == "volumes_from" && s.starts_with("container:") {
                continue;
            }
            add(value, s.split(':').next().unwrap_or_default(), field, None);
        }
    }
    deps
}

fn resources(node: &Node, dynamic: &mut bool) -> Vec<Resource> {
    let mut refs = vec![];
    for section in SECTIONS {
        let Some(list) = node.get(section) else {
            continue;
        };
        for item in list
            .items()
            .iter()
            .chain(list.entries().iter().map(|(key, _)| key))
        {
            let (source, name) = if let Some(s) = item.text() {
                let name = if section == "volumes" {
                    // Skip anonymous mounts and paths, including Windows drive letters.
                    let Some((name, target)) = s.split_once(':') else {
                        continue;
                    };
                    if name.len() == 1
                        && target.starts_with(['/', '\\'])
                        && target[1..].contains(':')
                    {
                        continue;
                    }
                    name
                } else {
                    s
                };
                (item, name)
            } else {
                if section == "volumes" && item.field("type") != Some("volume") {
                    continue;
                }
                let Some(source) = item.get("source") else {
                    continue;
                };
                (source, source.text().unwrap_or_default())
            };
            if name.contains('$') {
                *dynamic = true;
            } else if identifier(name) && !matches!(name, "." | "..") {
                refs.push(Resource {
                    section,
                    name: name.to_string(),
                    range: reference(source, name),
                    anchored: source.anchored,
                });
            }
        }
    }
    refs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_editor_work_to_compose_filenames() {
        for file in [
            "compose.yaml",
            "dir/docker-compose.yml",
            "C:\\work\\compose.yml",
        ] {
            assert_eq!(filename(file), Some(true));
        }
        for file in [
            "compose.dev.yaml",
            "services/docker-compose.override.yml",
            "compose-local.yml",
        ] {
            assert_eq!(filename(file), Some(false));
        }
        for file in [
            "config.yml",
            "compose.txt",
            "decompose.yml",
            "compose.yml.bak",
            "k8s.yaml",
        ] {
            assert_eq!(filename(file), None);
        }
    }

    #[test]
    fn handles_anchors_long_form_profiles_and_implicit_edges() {
        let stack = Stack::read(
            "compose.yml",
            r#"
x-client: &client
  profiles: [dev, test]
  depends_on:
    db: {condition: service_healthy, required: false}
services:
  app:
    <<: *client
    network_mode: service:gateway
    ipc: service:shared
    links: [cache:local]
    volumes_from: [storage:ro, container:external]
    pid: container:system
  db: {}
"#,
        )
        .unwrap();
        let app = &stack.services["app"];
        assert!(app.active("test") && app.active("*") && !app.active(""));
        assert_eq!(
            app.dependencies
                .iter()
                .map(|d| d.name.as_str())
                .collect::<Vec<_>>(),
            ["db", "gateway", "shared", "cache", "storage"]
        );
        assert_eq!(app.dependencies[0].wait, "healthy");
        assert_eq!(app.dependencies[0].required, Some(false));
        assert_eq!(
            stack.definition(Position::new(4, 4)),
            Some(stack.services["db"].range)
        );
        assert_eq!(stack.definition(Position::new(4, 9)), None);
    }

    #[test]
    fn resolves_named_resources_and_ignores_bind_mounts() {
        let stack = Stack::read(
            "compose.yaml",
            r#"services:
  web:
    volumes:
      - data:/app/data:ro
      - ./src:/app
      - /var/log
      - /var/log:/logs
      - C:\src:/app
      - {type: bind, source: src, target: /app}
      - {type: volume, source: mydata, target: /data}
    networks: {default: {}, lan: {}}
    configs: [settings]
    secrets: [{source: auth, target: token}]
volumes:
  data: {}
  mydata: {}
networks: {lan: {}}
configs: {settings: {}}
secrets: {auth: {}}
"#,
        )
        .unwrap();
        let resources = &stack.services["web"].resources;
        assert_eq!(resources.len(), 5);
        assert!(resources.iter().all(|r| stack.resource(r).is_some()));
        assert_eq!(
            stack.definition(Position::new(3, 10)).unwrap().start.line,
            14
        );
        assert!(stack.definition(Position::new(3, 16)).is_none());
    }
}
