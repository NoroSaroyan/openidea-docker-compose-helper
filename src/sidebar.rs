use crate::{
    Helper, checks, chinese,
    compose::{DependencyProblem, Stack, filename},
    ports::Problem,
    yaml,
};
use openidea_plugin::{
    Error, Invocation, Position, Project, Range, host,
    views::{View, ViewEvent, Viewport, Views},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::hash::{DefaultHasher, Hash, Hasher};

const VIEW: &str = "stack";
const FILE_LIMIT: u32 = 256;

// Paths and source coordinates never come from the web view. Each request
// refers to an index in the last response for the current project.
#[derive(Default)]
pub struct State {
    root: String,
    files: Vec<String>,
    file: usize,
    profile: String,
    prefer: Option<String>,
    revision: u32,
    digest: u64,
    locations: Vec<Position>,
    capped: bool,
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
enum Action {
    Refresh,
    File { revision: u32, index: usize },
    Profile { revision: u32, profile: String },
    Open { revision: u32, index: usize },
}

fn digest(text: &str) -> u64 {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

fn relative<'a>(root: &str, path: &'a str) -> Option<&'a str> {
    let rel = path
        .strip_prefix(root.trim_end_matches(['/', '\\']))?
        .strip_prefix(['/', '\\'])?;
    if rel.split(['/', '\\']).any(|s| matches!(s, "" | "." | ".."))
        || rel.chars().any(char::is_control)
    {
        return None;
    }
    filename(rel)?;
    Some(rel)
}

fn post(mut body: Value) -> Result<(), Error> {
    body["zh"] = json!(chinese());
    host::post_view_message(VIEW, &body.to_string())
}

// OpenIDEA provides the focused file name in the invocation. No editor text
// or selections are read; discover() only uses paths found in this project.
fn active_file(ctx: &Invocation) -> Option<String> {
    ctx.editor()
        .map(|e| e.path())
        .filter(|p| filename(p).is_some())
}

impl State {
    pub fn show(&mut self, ctx: &Invocation) -> Result<(), Error> {
        self.prefer = ctx
            .selected_paths()
            .into_iter()
            .find(|p| filename(p).is_some())
            .or_else(|| active_file(ctx));
        host::reveal_view(VIEW)?;
        post(json!({"show": true}))
    }

    fn discover(&mut self, project: &Project, root: &str) -> Result<(), Error> {
        let selected = self
            .prefer
            .take()
            .or_else(|| self.files.get(self.file).cloned());
        let mut files = project.find_files("**/*compose*.y*ml", FILE_LIMIT + 1)?;
        self.capped = files.len() > FILE_LIMIT as usize;
        files.truncate(FILE_LIMIT as usize);
        files.retain(|p| relative(root, p).is_some());
        files.sort_by_key(|path| {
            let rel = relative(root, path).unwrap_or_default();
            let base = rel.rsplit(['/', '\\']).next().unwrap_or_default();
            (
                rel.matches(['/', '\\']).count(),
                filename(base) != Some(true),
                base.starts_with("docker-"),
                rel.to_owned(),
            )
        });
        files.dedup();
        self.file = files
            .iter()
            .position(|p| Some(p) == selected.as_ref())
            .unwrap_or_default();
        if files.get(self.file) != selected.as_ref() || self.root != root {
            self.profile.clear();
        }
        self.root = root.into();
        self.files = files;
        Ok(())
    }

    fn respond(&mut self, project: &Project, action: Action) -> Result<Value, Error> {
        let root = project.root()?;
        let current = |revision| self.revision == revision && self.root == root;
        match action {
            Action::Refresh => self.discover(project, &root)?,
            Action::File { revision, index } if current(revision) && index < self.files.len() => {
                self.file = index;
                self.profile.clear();
            }
            Action::Profile { revision, profile } if current(revision) && profile.len() <= 128 => {
                self.profile = profile;
            }
            Action::Open { revision, index } if current(revision) => {
                let Some((&at, path)) = self.locations.get(index).zip(self.files.get(self.file))
                else {
                    return Ok(json!({"error": "stale"}));
                };
                if index != 0 && digest(&project.read_file(path)?) != self.digest {
                    return Ok(json!({"error": "changed"}));
                }
                host::open_location(path, at.line, at.character)?;
                return Ok(json!({"opened": true}));
            }
            _ => return Ok(json!({"error": "stale"})),
        }

        self.revision = self.revision.wrapping_add(1);
        self.locations.clear();
        let files: Vec<_> = self
            .files
            .iter()
            .filter_map(|path| relative(&root, path))
            .collect();
        let mut response = json!({
            "revision": self.revision, "files": files, "file": self.file, "capped": self.capped
        });
        let Some(path) = self.files.get(self.file) else {
            return Ok(response);
        };
        let Ok(text) = project.read_file(path) else {
            response["problem"] = json!("unreadable");
            return Ok(response);
        };
        self.locations.push(Position::default()); // Open YAML, even while the document is incomplete.
        self.digest = digest(&text);
        match Stack::read(path, &text) {
            Ok(stack) => {
                if self.profile != "*" && !stack.profiles.contains(&self.profile) {
                    self.profile.clear();
                }
                response["stack"] = self.describe(&stack);
            }
            Err(error) => {
                response["problem"] = match error {
                    yaml::Error::Limit => json!("limit"),
                    yaml::Error::Multiple => json!("multiple"),
                    yaml::Error::NoServices => json!("noServices"),
                    yaml::Error::Invalid(row) => {
                        response["line"] = json!(row + 1);
                        self.locations[0].line =
                            row.min(text.lines().count().saturating_sub(1) as u32);
                        json!("invalid")
                    }
                };
            }
        }
        Ok(response)
    }

    fn link(&mut self, range: Range) -> Value {
        self.locations.push(range.start);
        json!({"id": self.locations.len()-1, "line": range.start.line+1, "column": range.start.character+1})
    }

    fn describe(&mut self, stack: &Stack) -> Value {
        let report = checks::review(stack, &self.profile, chinese());
        let mut services = vec![];
        for (name, level) in &report.levels {
            let s = &stack.services[name];
            let dependencies: Vec<_> = s.dependencies.iter().map(|dep| {
                let mut row = json!({"name": dep.name, "required": dep.required, "wait": dep.wait, "at": self.link(dep.range)});
                if matches!(dep.problem, Some(DependencyProblem::Required(_))) {
                    row["invalidRequired"] = json!(true);
                }
                if let Some(target) = stack.services.get(&dep.name)
                    && !target.active(&self.profile)
                {
                    row["inactive"] = self.link(target.range);
                }
                row
            }).collect();
            let resources: Vec<_> = s
                .resources
                .iter()
                .map(|r| {
                    let target = stack.resource(r);
                    json!({"section": r.section, "name": r.name, "declared": target.is_some(),
                    "at": self.link(target.unwrap_or(r.range))})
                })
                .collect();
            let ports: Vec<_> = s.ports.iter().map(|port| {
                let mut row = match &port.binding {
                    Ok(b) => json!({
                        "ip": b.ip, "host": b.published.map(|p| p.to_string()), "target": b.target.to_string(),
                        "protocol": b.protocol, "pool": b.pool()
                    }),
                    Err(Problem::Variable) => json!({"variable": true}),
                    Err(_) => json!({"invalid": true}),
                };
                row["at"] = self.link(port.range);
                row
            }).collect();
            services.push(json!({
                "name": name, "at": self.link(s.range), "level": level, "profiles": s.profiles,
                "dependencies": dependencies, "resources": resources, "ports": ports, "hostNetwork": s.host_network
            }));
        }
        let issues: Vec<_> = report.issues.iter().map(|issue| {
            let other = issue.other.as_ref().map(|(name, at)| json!({"name": name, "at": self.link(*at)}));
            json!({"service": issue.owner, "code": issue.code, "message": issue.message, "at": self.link(issue.range), "other": other})
        }).collect();
        json!({
            "services": services, "total": stack.services.len(), "profiles": stack.profiles, "profile": self.profile,
            "variableProfile": stack.services.values().any(|s| s.variable_profile),
            "partial": stack.partial, "dynamic": stack.dynamic, "issues": issues, "limited": report.limited
        })
    }
}

impl Views for Helper {
    fn render(&mut self, _: &str, _: Option<Viewport>, _: &Invocation) -> Result<View, Error> {
        Ok(View::message("Docker Compose Helper"))
    }

    fn handle(&mut self, view: &str, event: ViewEvent, ctx: &Invocation) -> Result<(), Error> {
        let ViewEvent::Message(text) = event else {
            return Ok(());
        };
        if view != VIEW || text.len() > 1024 {
            return Ok(());
        }
        let Ok(action) = serde_json::from_str::<Action>(&text) else {
            return Ok(());
        };
        if matches!(action, Action::Refresh)
            && self.view.files.is_empty()
            && self.view.prefer.is_none()
        {
            self.view.prefer = active_file(ctx);
        }
        let response = match ctx.project() {
            Some(project) => self
                .view
                .respond(&project, action)
                .unwrap_or_else(|_| json!({"error": "read"})),
            None => json!({"error": "project"}),
        };
        post(response)
    }
}
