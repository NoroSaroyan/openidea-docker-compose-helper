//! Compiled by tests/host.sh in the actual OpenIDEA workspace.
#[rustfmt::skip]
mod common;

use ide_core::{CancellationToken, Pos};
use ide_host::plugins::*;
use ide_plugin::{HostError, Invocation, Limits, ProviderDocument, ViewEvent};
use parking_lot::Mutex;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

const ID: &str = "norosaroyan.docker-compose-helper";
const SIMPLE: &str = "services:\n  web: {image: nginx}\n";

fn root() -> PathBuf {
    std::env::var("COMPOSE_HELPER_ROOT").unwrap().into()
}

fn shop() -> String {
    std::fs::read_to_string(root().join("examples/shop/compose.yaml"))
        .unwrap()
        .replace("${DATABASE_PASSWORD}", "synthetic-private-value")
}

struct Workspace {
    project: PathBuf,
    unsaved: Mutex<Option<String>>,
}

impl PluginWorkspace for Workspace {
    fn projects(&self) -> Vec<PathBuf> {
        vec![self.project.clone()]
    }
    fn buffer_text(&self, path: &Path) -> Option<String> {
        if path == self.project.join("compose.yaml") {
            return self.unsaved.lock().clone();
        }
        None
    }
    fn document(&self, path: &Path) -> Option<(u64, String)> {
        self.buffer_text(path).map(|s| (2, s))
    }
    fn apply_edits(
        &self,
        _: &Path,
        _: u64,
        _: &[ide_core::TextEdit],
        _: bool,
    ) -> Result<u64, HostError> {
        panic!("no writes expected")
    }
    fn trusted(&self, _: &Path) -> bool {
        true
    }
    fn project_of(&self, _: &str) -> Option<PathBuf> {
        Some(self.project.clone())
    }
    fn publish_diagnostics(
        &self,
        _: &str,
        _: &Path,
        _: Vec<ide_core::Diagnostic>,
    ) -> Result<(), HostError> {
        panic!("no manual publishing expected")
    }
}

struct Fixture {
    _tmp: tempfile::TempDir,
    host: Arc<PluginHost>,
    workspace: Arc<Workspace>,
    events: Arc<Mutex<Vec<PluginEvent>>>,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let project = tmp.path().canonicalize().unwrap().join("project");
        std::fs::create_dir_all(project.join("deploy")).unwrap();
        std::fs::write(project.join("compose.yaml"), shop()).unwrap();
        std::fs::write(project.join("deploy/docker-compose.yml"), SIMPLE).unwrap();
        std::fs::write(project.join("unrelated.yaml"), "unrelated").unwrap();
        let events = Arc::new(Mutex::new(Vec::new()));
        let output = events.clone();
        let sink = Arc::new(move |_: Option<&str>, event: PluginEvent| output.lock().push(event));
        let host =
            Arc::new(PluginHost::new(tmp.path().join("plugins"), sink, Limits::default()).unwrap());
        let workspace = Arc::new(Workspace {
            project,
            unsaved: Mutex::new(None),
        });
        host.set_workspace(Some(workspace.clone()));
        let archive = PathBuf::from(std::env::var("COMPOSE_HELPER_ARCHIVE").unwrap());
        let dir = host.unpack_package(&archive).unwrap();
        let info = host.install_from_dir(&dir, &Consent::default()).unwrap();
        host.release_package_preview(&dir);
        assert!(info.error.is_none(), "{:?}", info.error);
        Self {
            _tmp: tmp,
            host,
            workspace,
            events,
        }
    }
    fn inv(&self) -> Invocation {
        Invocation {
            client: Some("compose-test".into()),
            workspace_root: Some(self.workspace.project.clone()),
            ..Default::default()
        }
    }
    fn doc(&self, text: &str) -> ProviderDocument {
        ProviderDocument {
            path: self.workspace.project.join("compose.yaml"),
            language: "yaml".into(),
            version: 2,
            text: text.into(),
        }
    }
    fn diagnostics(&self, doc: &ProviderDocument) -> Vec<ide_core::Diagnostic> {
        let mut results = self
            .host
            .provide_diagnostics(doc, &CancellationToken::new());
        assert_eq!(
            results.len(),
            1,
            "provider did not return under the default budget"
        );
        let (id, items) = results.remove(0);
        assert_eq!(id, ID);
        items
    }
    fn send(&self, request: Value) -> Option<Value> {
        self.events.lock().clear();
        self.host
            .view_event(
                ID,
                "stack",
                ViewEvent::Message {
                    text: request.to_string(),
                },
                self.inv(),
            )
            .unwrap();
        self.events.lock().iter().find_map(|e| match e {
            PluginEvent::ViewMessage {
                plugin_id,
                view,
                message,
            } if plugin_id == ID && view == "stack" => Some(serde_json::from_str(message).unwrap()),
            _ => None,
        })
    }
    fn refresh(&self) -> Value {
        self.send(json!({"action":"refresh"})).unwrap()
    }
}

#[test]
fn yaml_providers_dispatch_from_a_cold_host_and_follow_utf16_locations() {
    let f = Fixture::new();
    let doc = f.doc(&shop());
    let items = f.diagnostics(&doc);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].range.start, Pos::new(12, 20));
    assert_eq!(items[0].code.as_deref(), Some("host-port"));
    assert!(items[1].message.contains("apix"));
    let located = f.host.provide_definition(&doc, Pos::new(4, 17));
    assert_eq!(located.len(), 1);
    assert_eq!(located[0].path, doc.path);
    assert_eq!(located[0].range.start, Pos::new(5, 2));
    let with_emoji = f.doc("services:\n  api: {labels: ['🐳'], depends_on: [bad]}\n");
    let warnings = f.diagnostics(&with_emoji);
    assert_eq!(
        warnings[0].range.start.col as usize,
        "  api: {labels: ['🐳'], depends_on: ["
            .encode_utf16()
            .count()
    );
    let mut other = doc.clone();
    other.path = f.workspace.project.join("app.yaml");
    assert!(f.diagnostics(&other).is_empty());
    other.language = "rust".into();
    assert!(
        f.host
            .provide_diagnostics(&other, &CancellationToken::new())
            .is_empty()
    );
}

#[test]
fn packaged_completion_and_quick_fix_are_scoped_to_the_open_yaml() {
    let f = Fixture::new();
    let doc = f.doc(&shop());
    let items = f.host.provide_completion(&doc, Pos::new(27, 24), None);
    let (plugin, item) = items.iter().find(|(_, i)| i.label == "api").unwrap();
    assert_eq!(plugin, ID);
    assert_eq!(item.insert_text, "api");
    assert!(
        !items
            .iter()
            .any(|(_, i)| i.label == "worker" || i.label == "cache")
    );
    assert_eq!(item.replace.unwrap().start, Pos::new(27, 24));
    let selection = ide_core::Range::point(Pos::new(12, 21));
    let actions = f.host.provide_code_actions(&doc, selection);
    assert_eq!(actions.len(), 1);
    let (id, action) = &actions[0];
    assert_eq!(id, ID);
    assert_eq!(action.kind.as_deref(), Some("quickfix"));
    assert_eq!(action.edits.len(), 1);
    assert_eq!(action.edits[0].0, doc.path);
    let edit = &action.edits[0].1[0];
    assert_eq!(edit.new_text, "8081");
    assert_eq!(
        edit.range,
        ide_core::Range::new(Pos::new(12, 20), Pos::new(12, 24))
    );
    assert_eq!(std::fs::read_to_string(doc.path).unwrap(), shop());
}

#[test]
fn packaged_inspection_traces_and_repairs_service_references() {
    let f = Fixture::new();
    let doc = f.doc(&shop());
    let at = Pos::new(4, 17);
    let highlights = f.host.language_document_highlights(&doc, at);
    assert_eq!(highlights.len(), 3);
    assert!(
        highlights
            .iter()
            .any(|h| h.kind == "write" && h.range.start == Pos::new(5, 2))
    );
    let hovers = f.host.provide_hover(&doc, at);
    assert_eq!(hovers.len(), 1);
    let hover = &hovers[0].markdown;
    assert!(hover.contains("127.0.0.1:8080 → 3000/tcp"));
    assert!(hover.contains("`web`") && hover.contains("`monitor`"));
    assert!(!hover.contains("synthetic-private-value"));
    let port = Pos::new(12, 21);
    let hovers = f.host.provide_hover(&doc, port);
    assert_eq!(hovers.len(), 1);
    assert!(hovers[0].markdown.contains("127.0.0.1:8080 → 3000/tcp"));
    assert!(hovers[0].markdown.contains("`web` · L4"));
    let highlights = f.host.language_document_highlights(&doc, port);
    assert_eq!(highlights.len(), 2);
    assert_eq!(highlights[0].range.start, Pos::new(3, 13));
    let doc = f.doc("services:\n  app: {depends_on: [cahce]}\n  cache: {}\n");
    let diagnostic = &f.diagnostics(&doc)[0];
    let fixes = f.host.provide_code_actions(&doc, diagnostic.range);
    assert_eq!(fixes.len(), 1);
    let fix = &fixes[0].1;
    assert_eq!(fix.edits[0].1[0].new_text, "cache");
    assert_eq!(fix.edits[0].1[0].range, diagnostic.range);
    assert_eq!(std::fs::read_to_string(doc.path).unwrap(), shop());
}

// Exercise the same document, LSP aggregation and edit operations as the IDE.
// In particular no test supplies the language name to this path.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn editor_resolves_compose_yaml_and_applies_four_user_selected_fixes() {
    use ide_core::{Range, RequestId};
    use ide_host::{
        Host,
        ops::{doc, lsp, project},
    };
    use ide_lsp::types::GotoKind;

    let _guard = common::editor_providers_guard();
    let f = Fixture::new();
    let file = f.workspace.project.join("compose.yaml");
    let original = shop()
        .replace("service_healthy", "healthy")
        .replace("volumes:\n  store: {}\n", "");
    std::fs::write(&file, &original).unwrap();
    let host = Arc::new(Host::new(common::host_config(f._tmp.path())));
    host.open_project("main", &f.workspace.project).unwrap();
    project::project_trust_set(&host, f.workspace.project.clone(), true, false)
        .await
        .unwrap();
    f.host
        .set_workspace(Some(Arc::new(HostWorkspace(Arc::downgrade(&host)))));
    host.set_plugin_host(&f.host);
    set_editor_providers(Some(&f.host));
    let id = doc::doc_open(&host, "main", file.clone()).await.unwrap().id;
    let at = Pos::new(4, 17);
    let targets = lsp::lsp_goto(&host, "main", id, at, GotoKind::Definition, None)
        .await
        .unwrap();
    assert!(targets.iter().any(|t| t.range.start == Pos::new(5, 2)));
    let hover = lsp::lsp_hover(&host, "main", RequestId::next(), id, at)
        .await
        .unwrap();
    assert!(hover.is_some());
    let refs = lsp::lsp_document_highlights(&host, "main", id, at)
        .await
        .unwrap();
    assert_eq!(refs.len(), 3);
    let complete = |id, at| {
        lsp::lsp_completion(
            &host,
            "main",
            RequestId::next(),
            id,
            at,
            None,
            ide_host::ops::Channel::new(|_| {}), // Early results in 0.1.63
        )
    };
    // Replay the actual backend results alongside the IDE's own Compose
    // extension in CodeMirror. Native completion support differs by version.
    let other = "services:\n  api: {}\n  helper:\n    depends_on:\n      - ap\n  proxy:\n    network_mode: 'service:apix'\n  client:\n    depends_on: [ap]\n  worker: {depends_on: [ap]}\n";
    let aux = f.workspace.project.join("deploy/docker-compose.yml");
    std::fs::write(&aux, other).unwrap();
    let aux_id = doc::doc_open(&host, "main", aux).await.unwrap().id;
    let mut cases = vec![];
    for (doc, text, line, marker, label) in [
        (id, original.as_str(), 27, "apix", "api"),
        (aux_id, other, 4, "ap", "api"),
        (aux_id, other, 6, "apix", "api"),
        (aux_id, other, 8, "ap", "api"),
        (aux_id, other, 9, "ap", "api"),
        (id, original.as_str(), 8, "healthy", "service_healthy"),
    ] {
        let column = text.lines().nth(line).unwrap().find(marker).unwrap();
        let start = text.lines().take(line).map(|s| s.len() + 1).sum::<usize>() + column;
        let caret = usize::from(label == "api") * 2;
        let result = complete(doc, Pos::new(line as u32, (column + caret) as u32))
            .await
            .unwrap();
        if line == 6 || line == 9 || label == "service_healthy" {
            assert!(result.items.iter().any(|i| i.label == label));
        }
        let mut expected = text.to_owned();
        expected.replace_range(start..start + marker.len(), label);
        cases.push(json!({"text": text, "line":line + 1, "anchor":start + caret, "result":result, "label":label, "expected":expected}));
    }
    std::fs::write(
        root().join("dist/completion-fixture.json"),
        json!(cases).to_string(),
    )
    .unwrap();

    // Resolve the target's invalid condition first. An unresolved service is
    // deliberately ineligible for a suggested reference change.
    let mut previews = vec![];
    for (pos, expected) in [
        (Pos::new(8, 24), "service_healthy"),
        (Pos::new(12, 21), "8081"),
        (Pos::new(27, 25), "apix to api"),
        (Pos::new(20, 15), "Declare volume store"),
    ] {
        let fixes = lsp::lsp_code_actions(
            &host,
            "main",
            id,
            Range::point(pos),
            vec!["quickfix".into()],
        )
        .await
        .unwrap_or_else(|e| panic!("requesting {expected}: {e:?}"));
        let fix = fixes
            .into_iter()
            .find(|f| f.title.contains(expected))
            .expect("missing Compose quick fix");
        assert_eq!(fix.disabled_reason, None);
        assert!(!fix.is_preferred);
        let before = doc::doc_snapshot(&host, "main", id).await.unwrap().text;
        let diagnostics = f.diagnostics(&f.doc(&before));
        let action = json!(fix);
        lsp::lsp_apply_code_action(&host, "main", id, fix)
            .await
            .unwrap();
        let after = doc::doc_snapshot(&host, "main", id).await.unwrap().text;
        previews.push(
            json!({"before":before, "after":after, "at":pos, "action":action,
                            "path":file, "diagnostics":diagnostics}),
        );
    }
    let fixtures = json!(previews)
        .to_string()
        .replace(file.to_str().unwrap(), "/shop/compose.yaml")
        .replace("synthetic-private-value", "${DATABASE_PASSWORD}");
    std::fs::write(root().join("dist/action-fixture.json"), fixtures).unwrap();
    let edited = doc::doc_snapshot(&host, "main", id).await.unwrap();
    assert_eq!(
        edited.text,
        shop()
            .replace("published: \"8080\"", "published: \"8081\"")
            .replace("apix", "api")
    );
    let refresh = f.refresh();
    assert_eq!(refresh["stack"]["issues"], json!([]));
    set_editor_providers(None);
}

#[test]
fn cold_editor_command_opens_the_active_compose_file_without_editor_read() {
    let f = Fixture::new();
    let mut command = f.inv();
    command.editor = Some(ide_plugin::EditorContext {
        path: f.workspace.project.join("deploy/docker-compose.yml"),
        language: "yaml".into(),
        ..Default::default()
    });
    f.host
        .run_command(ID, "show", None, command.clone())
        .unwrap();
    assert_eq!(f.refresh()["file"], 1);
    command
        .selected_paths
        .push(f.workspace.project.join("compose.yaml"));
    f.host.run_command(ID, "show", None, command).unwrap();
    assert_eq!(f.refresh()["file"], 0);
}

#[test]
fn archived_view_contributions_review_and_navigation_are_consistent() {
    let f = Fixture::new();
    let info = f.host.info_of(ID).unwrap();
    assert_eq!(info.capabilities.len(), 1);
    assert!(info.capabilities[0].reason_locales["zh"].contains("文件"));
    assert!(info.description_locales["zh-CN"].contains("端口"));
    assert!(info.change_notes_locales["zh-CN"].contains("端口"));
    let assets = f.host.assets(ID, "viewIcon/").unwrap();
    assert_eq!(assets[0].0, "viewIcon/stack");
    let views = f.host.ui_items("views");
    let menus = f.host.ui_items("menus");
    assert_eq!(views.len(), 1);
    assert_eq!(menus.len(), 4);
    f.host.run_command(ID, "show", None, f.inv()).unwrap();
    assert!(
        f.events
            .lock()
            .iter()
            .any(|e| matches!(e,PluginEvent::RevealView{view,..} if view=="stack"))
    );
    let first = f.refresh();
    assert_eq!(
        first["files"],
        json!(["compose.yaml", "deploy/docker-compose.yml"]),
        "{first}"
    );
    assert_eq!(first["stack"]["issues"].as_array().unwrap().len(), 2);
    assert_eq!(first["stack"]["services"].as_array().unwrap().len(), 5);
    assert!(!first.to_string().contains("synthetic-private-value"));
    let db = first["stack"]["services"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["name"] == "db")
        .unwrap();
    assert_eq!(db["resources"][0]["name"], "store");
    assert_eq!(db["resources"][0]["at"]["line"], 35);
    assert!(!first.to_string().contains("/var/lib/postgresql"));
    let ports = &first["stack"]["issues"][0];
    for (at, line) in [(&ports["at"], 12), (&ports["other"]["at"], 3)] {
        let reply = f
            .send(json!({"action":"open","revision":first["revision"],"index":at["id"]}))
            .unwrap();
        assert_eq!(reply["opened"], true);
        assert!(f.events.lock().iter().any(|e| matches!(e,PluginEvent::OpenLocation{path,line:n,..} if path.0==f.workspace.project.join("compose.yaml") && *n==line)));
    }
    let dev = f
        .send(json!({"action":"profile","revision":first["revision"],"profile":"dev"}))
        .unwrap();
    assert_eq!(dev["stack"]["services"].as_array().unwrap().len(), 6);
    let second = f
        .send(json!({"action":"file","revision":dev["revision"],"index":1}))
        .unwrap();
    assert_eq!(second["stack"]["total"], 1);
    let mut command = f.inv();
    command
        .selected_paths
        .push(f.workspace.project.join("compose.yaml"));
    f.host.run_command(ID, "show", None, command).unwrap();
    assert_eq!(f.refresh()["file"], 0);
    f.host.set_ui_locale("zh-CN");
    let zh = f.refresh();
    assert_eq!(zh["zh"], true);
    assert!(
        zh["stack"]["issues"][0]["message"]
            .as_str()
            .unwrap()
            .contains("主机端口")
    );
    f.host.set_ui_locale("en");
    *f.workspace.unsaved.lock() = Some(
        "services:\n  web: {ports: ['8080:80', '8080:81', '8081:82'], depends_on: {db: {required: '${DB_REQUIRED}', condition: '${WAIT}'}}}\n  db: {profiles: ['${PROFILE}']}\n".into(),
    );
    let dynamic = f.refresh();
    assert_eq!(dynamic["stack"]["variableProfile"], true);
    assert_eq!(dynamic["stack"]["services"].as_array().unwrap().len(), 1);
    let all = f
        .send(json!({"action":"profile","revision":dynamic["revision"],"profile":"*"}))
        .unwrap();
    assert_eq!(all["stack"]["services"].as_array().unwrap().len(), 2);
    for private in ["DB_REQUIRED", "WAIT", "PROFILE"] {
        assert!(!all.to_string().contains(private));
    }
    *f.workspace.unsaved.lock() = Some(
        "services:\n  web: {ports: ['9000-9010:8000-8010'], depends_on: [db, db]}\n  db: {}\n  web-dev: {depends_on: {db: {required: invalid, condition: service_started}}}\n  job: {depends_on: {db: {}}}\n".into(),
    );
    let ranges = f.refresh();
    assert_eq!(ranges["stack"]["issues"].as_array().unwrap().len(), 3);
    std::fs::write(
        root().join("dist/window-fixture.json"),
        json!({
            "id":ID,"views":views,"menus":menus,"commands":f.host.ui_items("commands"),
            "first":first,"dev":dev,"second":second,"zh":zh,"dynamic":dynamic,"all":all,"ranges":ranges,
            "icon":info.icon,"assets":assets,"commandAssets":f.host.assets(ID, "commandIcon/").unwrap(),
            "locales":f.host.ui_items("locales"), "zhCatalog":f.host.assets(ID, "locale/zh").unwrap()
        })
        .to_string(),
    )
    .unwrap();
}

#[test]
fn unsaved_changes_cannot_silently_redirect_open_requests() {
    let f = Fixture::new();
    let first = f.refresh();
    let link = &first["stack"]["issues"][1]["at"]["id"];
    *f.workspace.unsaved.lock() = Some(SIMPLE.into());
    let changed = f
        .send(json!({"action":"open","index":link,"revision":first["revision"]}))
        .unwrap();
    assert_eq!(changed["error"], "changed");
    assert!(
        !f.events
            .lock()
            .iter()
            .any(|e| matches!(e, PluginEvent::OpenLocation { .. }))
    );
    let after = f.refresh();
    assert_eq!(after["stack"]["total"], 1);
    assert!(
        f.send(json!({"action":"open","index":0,"path":"/etc/hosts","revision":after["revision"]}))
            .is_none()
    );
    assert_eq!(
        std::fs::read_to_string(f.workspace.project.join("compose.yaml")).unwrap(),
        shop()
    );
}

#[test]
fn editor_handles_large_and_pathological_documents_with_default_budgets() {
    let f = Fixture::new();
    assert!(f.diagnostics(&f.doc(SIMPLE)).is_empty());
    let mut text = "services:\n".to_string();
    for n in 0..250 {
        text.push_str(&format!(
            "  svc{n}: {{image: example, depends_on: [svc{}], ports: ['{}:80']}}\n",
            n + 1,
            n + 8000
        ));
    }
    let start = Instant::now();
    let results = f.diagnostics(&f.doc(&text));
    eprintln!("250 services: {:?}", start.elapsed());
    assert_eq!(results.len(), 1);
    assert!(results[0].message.contains("svc250"));
    for bad in [
        "x".repeat(220_000),
        "[".repeat(5000),
        format!("{}{}", " ".repeat(188_000), "# tail"),
    ] {
        assert!(f.diagnostics(&f.doc(&bad)).is_empty());
    }
    assert_eq!(f.diagnostics(&f.doc(&shop())).len(), 2);
}

#[test]
fn dense_project_fits_the_editor_and_sidebar_budgets() {
    let f = Fixture::new();
    let mut text = "services:\n".to_string();
    for i in 0..256 {
        let upstream = (i + 1..=usize::min(i + 8, 255))
            .map(|n| format!("s{n}"))
            .collect::<Vec<_>>()
            .join(", ");
        text.push_str(&format!(
            "  s{i}: {{image: example, depends_on: [{upstream}], ports: ['{}:80', '{}:443']}}\n",
            8000 + i,
            9000 + i,
        ));
    }
    assert_eq!(f.diagnostics(&f.doc(&shop())).len(), 2);
    let start = Instant::now();
    assert!(f.diagnostics(&f.doc(&text)).is_empty());
    eprintln!(
        "256 services, 512 ports and 2012 dependencies: {:?}",
        start.elapsed()
    );
    *f.workspace.unsaved.lock() = Some(text);
    let page = f.refresh();
    let stack = &page["stack"];
    assert_eq!(stack["services"].as_array().unwrap().len(), 256);
    assert_eq!(stack["services"][0]["level"], 256);
    assert_eq!(stack["issues"], json!([]));
    assert_eq!(f.diagnostics(&f.doc(&shop())).len(), 2);
}
