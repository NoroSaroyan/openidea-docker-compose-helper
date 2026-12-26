use super::*;
use openidea_plugin::{
    mock::MockHost,
    views::{ViewEvent, Views},
};
use serde_json::{Value, json};

const SHOP: &str = include_str!("../examples/shop/compose.yaml");
const SIMPLE: &str = "services:\n  web: {image: nginx}\n";

fn project() -> MockHost {
    let m = MockHost::install().with_capabilities(&["project.read"]);
    m.set_project_root(Some("/shop"));
    m.add_file(
        "compose.yaml",
        &SHOP.replace("${DATABASE_PASSWORD}", "synthetic-private-value"),
    );
    m.add_file("deploy/docker-compose.yml", SIMPLE);
    m.add_file("not-compose.yml", "unrelated");
    m.add_file(".env", "private-env-value");
    m
}

fn send(h: &mut Helper, m: &MockHost, request: Value) -> Value {
    let count = m.view_messages().len();
    h.handle(
        "stack",
        ViewEvent::Message(request.to_string()),
        &m.invocation(),
    )
    .unwrap();
    let messages = m.view_messages();
    assert_eq!(messages.len(), count + 1);
    let (view, body) = messages.last().unwrap();
    assert_eq!(view, "stack");
    serde_json::from_str(body).unwrap()
}

fn refresh(h: &mut Helper, m: &MockHost) -> Value {
    send(h, m, json!({"action":"refresh"}))
}

#[test]
fn navigation_and_diagnostics_use_the_unsaved_document() {
    let m = project();
    m.open_editor("/shop/compose.yaml", "yaml", SHOP, &[]);
    let mut h = Helper::default();
    let doc = m.provider_document().unwrap();
    let warnings = h.diagnostics(&doc);
    assert_eq!(warnings.len(), 2);
    assert_eq!(warnings[0].range.start, Position::new(12, 20));
    assert_eq!(warnings[0].code.as_deref(), Some("host-port"));
    assert_eq!(
        warnings[0].related[0].location.range.start,
        Position::new(3, 13)
    );
    assert_eq!(warnings[1].code.as_deref(), Some("missing-service"));
    assert_eq!(
        h.definition(&doc, Position::new(4, 18))[0].range.start,
        Position::new(5, 2)
    );
    assert!(h.definition(&doc, Position::new(4, 9)).is_empty());
    m.set_locale("zh-CN");
    assert!(h.diagnostics(&doc)[0].message.contains("主机端口"));
    m.open_editor("/shop/compose.yaml", "yaml", SIMPLE, &[]);
    assert!(h.diagnostics(&m.provider_document().unwrap()).is_empty());
    assert_eq!(refresh(&mut h, &m)["stack"]["total"], 1);
}

#[test]
fn navigation_accepts_utf8_bom_and_explicit_default_networks() {
    let _m = project();
    let mut h = Helper::default();
    let (doc, at) = at_caret(
        "\u{feff}services:\r\n  api: {networks: [def|ault]}\r\nnetworks: {default: {external: true}}",
    );
    let targets = h.definition(&doc, at);
    assert_eq!(targets.len(), 1);
    assert_eq!(targets[0].range.start, Position::new(2, 11));
    assert_eq!(h.document_highlights(&doc, at).len(), 2);
    let (doc, at) = at_caret("\u{feff}services: {api: {depends_on: [ca|che]}, cache: {}}");
    let target = h.definition(&doc, at)[0].range;
    assert_eq!(
        replace(&doc, target, "redis"),
        doc.text.replace("cache: {}", "redis: {}")
    );
    let (doc, at) = at_caret("services: {api: {networks: [def|ault]}}");
    assert!(h.definition(&doc, at).is_empty());
    assert!(h.diagnostics(&doc).is_empty());
}

#[test]
fn hover_and_highlights_trace_only_the_same_compose_symbol() {
    let m = project();
    let mut h = Helper::default();
    let sample = "services:\n  web: {depends_on: [cache], environment: {API_KEY: sensitive-value}}\n  cache: {image: private.local/image, ports: ['${PORT:-8080}:8080', '127.0.0.1:6543:5432'], volumes: ['cache:/data']}\n  jobs: {network_mode: 'service:cache'}\nvolumes: {cache: {}}";
    let (doc, at) = at_caret(&sample.replace("[cache]", "[ca|che]"));
    let hover = h.hover(&doc, at).unwrap();
    assert!(hover.markdown.contains("`cache`"));
    assert!(hover.markdown.contains("`web`") && hover.markdown.contains("`jobs`"));
    assert!(hover.markdown.contains("127.0.0.1:6543 → 5432/tcp"));
    for private in [
        "sensitive-value",
        "API_KEY",
        "8080",
        "PORT",
        "private.local",
    ] {
        assert!(!hover.markdown.contains(private));
    }
    let refs = h.document_highlights(&doc, at);
    assert_eq!(refs.len(), 3);
    assert_eq!(refs.iter().filter(|r| r.kind == "write").count(), 1);
    assert!(
        refs.iter()
            .any(|r| Some(r.range) == hover.range && r.kind == "read")
    );
    assert_eq!(refs, h.document_highlights(&doc, Position::new(2, 4)));
    let (doc, at) = at_caret(&sample.replace("cache:/data", "ca|che:/data"));
    let volume = h.document_highlights(&doc, at);
    assert_eq!(volume.len(), 2);
    assert!(
        volume
            .iter()
            .any(|r| r.range.start.line == 4 && r.kind == "write")
    );
    let info = h.hover(&doc, at).unwrap().markdown;
    assert!(info.contains("volumes") && !info.contains("jobs"));
    m.set_locale("zh-CN");
    assert!(h.hover(&doc, at).unwrap().markdown.contains("引用"));
    assert!(h.hover(&doc, Position::new(2, 12)).is_none());
    assert!(h.document_highlights(&doc, Position::new(2, 12)).is_empty());
}

#[test]
fn port_hover_and_highlights_explain_both_sides_of_a_collision() {
    let m = project();
    let mut helper = Helper::default();
    let (doc, at) = at_caret(
        "services:\n  proxy: {ports: ['127.0.0.1:8081:81', '8081:82/udp']}\n  app: {ports: ['80|80-8082:80-82']}\n  debug: {profiles: [dev], ports: ['8081:8080']}\n  pool: {ports: ['8080-8090:80']}\n  host: {network_mode: host, ports: ['8081:81']}",
    );
    let info = helper.hover(&doc, at).unwrap();
    assert!(info.markdown.contains("8080-8082 → 80-82/tcp"));
    assert!(info.markdown.contains("`proxy` · L2"));
    assert!(!info.markdown.contains("debug") && !info.markdown.contains("pool"));
    let highlighted = helper.document_highlights(&doc, at);
    assert_eq!(highlighted.len(), 2);
    assert_eq!(highlighted[0].range.start.line, 1);
    assert_eq!(Some(highlighted[1].range), info.range);
    assert_eq!(
        helper.document_highlights(&doc, highlighted[0].range.start),
        highlighted
    );
    m.set_locale("zh-CN");
    let cn = helper.hover(&doc, highlighted[0].range.start).unwrap();
    assert!(cn.markdown.contains("冲突") && cn.markdown.contains("`app` · L3"));
}

#[test]
fn port_hover_handles_pools_automatic_and_inactive_bindings_without_disclosing_variables() {
    let _m = project();
    let mut h = Helper::default();
    for (spec, expected) in [
        ("'63|79'", "auto → 6379/tcp"),
        ("'[::1]:90|00:9000/udp'", "[::1]:9000 → 9000/udp"),
        ("{published: '30|00-3010', target: 3000}", "one host port"),
    ] {
        let (doc, at) = at_caret(&format!("services: {{web: {{ports: [{spec}]}}}}"));
        assert!(h.hover(&doc, at).unwrap().markdown.contains(expected));
        assert!(h.document_highlights(&doc, at).is_empty());
    }
    let (doc, at) = at_caret("services: {job: {ports: ['${PRI|VATE_PORT:-9000}:80']}}");
    assert!(h.hover(&doc, at).is_none());
    let (doc, at) = at_caret(
        "services: {db: {ports: ['8080:80']}, web: {ports: ['8|080:80'], profiles: [dev]}}",
    );
    assert!(!h.hover(&doc, at).unwrap().markdown.contains("`db`"));
    assert!(h.document_highlights(&doc, at).is_empty());
}

#[test]
fn provider_ignores_unrelated_and_incomplete_yaml() {
    let m = project();
    let mut h = Helper::default();
    for (name, body) in [
        ("values.yaml", SHOP),
        ("compose.yml", "services:\n  api: ["),
        ("docker-compose.yaml", ""),
    ] {
        m.open_editor(&format!("/shop/{name}"), "yaml", body, &[]);
        let doc = m.provider_document().unwrap();
        assert!(h.diagnostics(&doc).is_empty());
        assert!(h.definition(&doc, Position::new(4, 18)).is_empty());
        assert!(h.hover(&doc, Position::new(4, 18)).is_none());
        assert!(h.document_highlights(&doc, Position::new(4, 18)).is_empty());
        assert!(h.completion(&doc, Position::new(4, 18), None).is_empty());
        assert!(h.code_actions(&doc, Default::default()).is_empty());
    }
}

// A vertical bar marks the caret, including in an empty scalar.
fn at_caret(sample: &str) -> (Document, Position) {
    let at = openidea_plugin::text::position(sample, sample.find('|').unwrap());
    (
        Document {
            path: "/shop/compose.yaml".into(),
            language: "yaml".into(),
            text: sample.replacen('|', "", 1),
            ..Default::default()
        },
        at,
    )
}

fn replace(doc: &Document, range: openidea_plugin::Range, value: &str) -> String {
    let byte = |at| openidea_plugin::text::offset(&doc.text, at).unwrap();
    let mut result = doc.text.clone();
    result.replace_range(byte(range.start)..byte(range.end), value);
    result
}

#[test]
fn completions_replace_only_a_reference_and_omit_self_and_existing_dependencies() {
    let _m = project();
    let mut h = Helper::default();
    let sample = "services:\r\n  api: {labels: ['🐳'], depends_on: [cache, 'da|ta-typo']}\r\n  cache: {}\r\n  data-store: {}";
    let (doc, at) = at_caret(sample);
    let items = h.completion(&doc, at, None);
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].label, "data-store");
    assert_eq!(
        replace(&doc, items[0].replace.unwrap(), &items[0].insert_text),
        sample.replace("da|ta-typo", "data-store")
    );
    for (field, expected) in [
        ("depends_on:\n      - '|'", "db"),
        ("depends_on: [|]", "db"),
        ("depends_on: {d|: {condition: service_healthy}}", "db"),
        ("network_mode: service:|", "db"),
        ("links: ['|:primary']", "db"),
        ("volumes: ['|:/data:ro']", "store"),
        (
            "volumes: [{type: volume, source: |, target: /data}]",
            "store",
        ),
        ("networks: [|]", "lan"),
        ("secrets: [{source: t|}]", "token"),
        ("configs: [|]", "config"),
    ] {
        let (doc, at) = at_caret(&format!(
            "services:\n  db: {{}}\n  api:\n    {field}\nvolumes: {{store: {{}}}}\nnetworks: {{lan: {{}}}}\nsecrets: {{token: {{}}}}\nconfigs: {{config: {{}}}}"
        ));
        let items = h.completion(&doc, at, None);
        assert_eq!(items.len(), 1, "{field}");
        assert_eq!(items[0].insert_text, expected);
    }
}

#[test]
fn supplement_native_compose_completion_by_host_version_and_yaml_shape() {
    let _m = project();
    for (field, old, new) in [
        ("depends_on:\n      - d|", false, false),
        ("depends_on:\n      - 'd|'", true, false),
        (
            "depends_on:\n      d|: {condition: service_started}",
            false,
            false,
        ),
        ("depends_on: [d|]", true, false),
        ("depends_on: [d|bb]", true, true),
        ("network_mode: service:d|", true, true),
        ("ipc: 'service:d|'", true, true),
        ("volumes:\n      - d|:/data", true, true),
    ] {
        let (doc, at) = at_caret(&format!(
            "services:\n  db: {{}}\n  api:\n    {field}\nvolumes: {{data: {{}}}}"
        ));
        for (native_inline_lists, expected) in [(false, old), (true, new)] {
            let mut h = Helper {
                native_inline_lists,
                ..Default::default()
            };
            assert_eq!(
                !h.completion(&doc, at, None).is_empty(),
                expected,
                "{field}"
            );
        }
    }
}

#[test]
fn dependency_options_offer_compose_values_with_explanations_only_in_context() {
    let m = project();
    let mut helper = Helper::default();
    for (field, expected) in [
        (
            "condition: |",
            vec![
                "service_started",
                "service_healthy",
                "service_completed_successfully",
            ],
        ),
        (
            "condition: 'serv|ice_healty'",
            vec![
                "service_started",
                "service_healthy",
                "service_completed_successfully",
            ],
        ),
        (
            "condition: service_started, required: t|",
            vec!["true", "false"],
        ),
    ] {
        let sample =
            format!("services:\r\n  api: {{depends_on: {{db: {{{field}}}}}}} # keep\r\n  db: {{}}");
        let (doc, at) = at_caret(&sample);
        let choices = helper.completion(&doc, at, None);
        assert_eq!(
            choices.iter().map(|x| x.label.as_str()).collect::<Vec<_>>(),
            expected,
            "{field}"
        );
        for choice in choices {
            assert!(!choice.detail.unwrap().is_empty());
            let fixed = replace(&doc, choice.replace.unwrap(), &choice.insert_text);
            assert!(fixed.contains(" # keep\r\n"));
            assert!(fixed.contains(&choice.label));
            assert!(!fixed.contains("healty"));
            assert!(
                checks::review(&Stack::read(&doc.path, &fixed).unwrap(), "", false)
                    .issues
                    .is_empty()
            );
        }
    }
    m.set_locale("zh-CN");
    let (doc, at) = at_caret("services: {api: {depends_on: {db: {condition: |}}}, db: {}}");
    assert!(
        helper.completion(&doc, at, None)[1]
            .detail
            .as_ref()
            .unwrap()
            .contains("健康")
    );
}

#[test]
fn disabled_health_checks_block_required_dependents_and_healthy_suggestions() {
    let _m = project();
    let (doc, at) = at_caret(
        "services:\n  web: {depends_on: [api]}\n  api: {depends_on: {db: {condition: service_he|althy}}}\n  db: {healthcheck: {disable: true}}\n  log: {depends_on: {db: {condition: service_healthy, required: false}}}\n",
    );
    let stack = Stack::read(&doc.path, &doc.text).unwrap();
    let r = checks::review(&stack, "", false);
    assert_eq!(r.issues.len(), 1);
    assert_eq!(r.issues[0].code, "healthcheck-disabled");
    assert_eq!(r.levels["api"], None);
    assert_eq!(r.levels["web"], None);
    assert_eq!(r.levels["log"], Some(2));
    let suggestions = Helper::default().completion(&doc, at, None);
    assert_eq!(
        suggestions
            .iter()
            .map(|s| s.label.as_str())
            .collect::<Vec<_>>(),
        ["service_started", "service_completed_successfully"]
    );
}

#[test]
fn dependency_completions_avoid_direct_and_transitive_cycles_across_profiles() {
    let _m = project();
    let (doc, at) = at_caret(
        "services:\n  web: {depends_on: [api]}\n  api: {depends_on: [|]}\n  proxy: {network_mode: 'service:web'}\n  tools: {links: [proxy], profiles: [dev]}\n  db: {}\n  worker: {depends_on: [db]}\n",
    );
    let items = Helper::default().completion(&doc, at, None);
    assert_eq!(
        items.iter().map(|x| x.label.as_str()).collect::<Vec<_>>(),
        ["db", "worker"]
    );
}

#[test]
fn unrelated_yaml_values_comments_and_bind_mounts_get_no_reference_suggestions() {
    let _m = project();
    for field in [
        "image: d|",
        "environment: {depends_on: [|]}",
        "links: ['db:pr|']",
        "depends_on: [${D|B}]",
        "depends_on: [db] # d|",
        "volumes: ['./d|:/app']",
        "volumes: [{type: bind, source: d|, target: /data}]",
        "command: 'depends_on: [d|]'",
        "environment: {condition: serv|ice_healthy}",
        "depends_on: {db: {condition: '${HEA|LTH}'}}",
        "labels: {required: t|}",
    ] {
        let (doc, at) = at_caret(&format!(
            "services:\n  db: {{}}\n  api:\n    {field}\nvolumes: {{data: {{}}}}"
        ));
        assert!(
            Helper::default().completion(&doc, at, None).is_empty(),
            "{field}"
        );
    }
}

#[test]
fn port_fix_changes_only_the_chosen_host_number_and_avoids_other_profiles_and_pools() {
    let m = project();
    let mut h = Helper::default();
    for mapping in [
        "'127.0.0.1:80|80:8080/tcp'",
        "'[::1]:80|80:8080'",
        "{target: 8080, published: \"80|80\"}",
        "{published: 80|80, target: 8080}",
    ] {
        let sample = format!(
            "services:\r\n  a: {{ports: ['8080:80']}}\r\n  b: {{labels: ['🐳'], ports: [{mapping}]}} # 8080\r\n  c: {{profiles: [dev], ports: ['8081-8090:81', '8091:91/udp']}}\r\n"
        );
        let (mut doc, at) = at_caret(&sample);
        let selection = openidea_plugin::Range::new(at, at);
        let actions = h.code_actions(&doc, selection);
        assert_eq!(actions.len(), 1, "{mapping}");
        let action = &actions[0];
        assert_eq!(action.kind.as_deref(), Some("quickfix"));
        assert!(action.title.contains("8092"));
        assert_eq!(action.edits.len(), 1);
        assert_eq!(action.edits[0].0, doc.path);
        assert_eq!(action.edits[0].1.len(), 1);
        let edit = &action.edits[0].1[0];
        doc.text = replace(&doc, edit.range, &edit.text);
        assert_eq!(doc.text, sample.replace("80|80", "8092"));
        assert!(h.diagnostics(&doc).is_empty());
        assert!(h.code_actions(&doc, selection).is_empty());
    }
    m.set_locale("zh-CN");
    let (doc, at) = at_caret("services: {a: {ports: ['80|80:80']}, b: {ports: ['8080:81']}}");
    let actions = h.code_actions(&doc, openidea_plugin::Range::new(at, at));
    assert!(actions[0].title.contains("主机端口"));
}

#[test]
fn no_port_edit_for_anchors_ranges_variables_or_a_different_mapping() {
    let _m = project();
    for sample in [
        "services: {a: {ports: ['8080:80']}, b: {ports: ['|8080-8081:90-91']}}",
        "services: {a: {ports: ['8080:80']}, b: {ports: ['|8080-8090:90']}}",
        "services: {a: {ports: ['8080:80']}, b: {ports: ['|${PORT:-8080}:90']}}",
        "services: {a: {ports: ['8080:80']}, b: {ports: ['8080:90', '|80:98']}}",
        "services: {a: {ports: ['65535:80']}, b: {ports: ['|65535:90']}}",
        "services: {a: {ports: &ports ['|8080:80']}, b: {ports: *ports}}",
        "services: {a: {ports: ['8080:80']}, b: {ports: [&port '|8080:90']}}",
        "services: {a: {ports: ['8080:80']}, b: {ports: [\"|80\\x380:90\"]}}",
        "include: [base.yml]\nservices: {a: {ports: ['8080:80']}, b: {ports: ['|8080:90']}}",
    ] {
        let (doc, at) = at_caret(sample);
        assert!(
            Helper::default()
                .code_actions(&doc, openidea_plugin::Range::new(at, at))
                .is_empty(),
            "{sample}"
        );
    }
}

#[test]
fn variable_container_values_do_not_hide_literal_reserved_host_ports() {
    let _m = project();
    let (doc, at) = at_caret(
        "services:\n  web: {ports: ['8080:80']}\n  api: {ports: ['808|0:81']}\n  tools:\n    profiles: [dev]\n    ports:\n      - '127.0.0.1:8081:${TARGET}'\n      - {published: '8082-8090', target: '${PORT}', host_ip: '${IP}'}\n      - '8091:${HTTP_PORT:-80}'\n      - '8092:80/${PROTOCOL:-tcp}'\n      - '${HOST:-127.0.0.1}:8093:${TARGET:-${PORT:-90}}'\n",
    );
    let fixes = Helper::default().code_actions(&doc, Range::new(at, at));
    assert_eq!(fixes[0].edits[0].1[0].text, "8094");
}

#[test]
fn service_and_resource_fixes_require_one_clear_literal_match() {
    let m = project();
    let mut h = Helper::default();
    for (field, new) in [
        ("depends_on: [ca|hce]", "cache"),
        (
            "depends_on: {'cach|': {condition: service_healthy}}",
            "cache",
        ),
        ("network_mode: 'service:ca|cche'", "cache"),
        ("links: ['cac|he1:primary']", "cache"),
        ("volumes: ['dta|a:/data:ro']", "data"),
        ("networks: [priva|tte]", "private"),
        ("configs: [{source: settin|s}]", "settings"),
        ("secrets: [aut|h1]", "auth"),
    ] {
        let sample = format!(
            "services:\r\n  api:\r\n    {field} # keep\r\n  cache: {{}}\r\nvolumes: {{data: {{}}}}\r\nnetworks: {{private: {{}}}}\r\nconfigs: {{settings: {{}}}}\r\nsecrets: {{auth: {{}}}}"
        );
        let (mut doc, at) = at_caret(&sample);
        let actions = h.code_actions(&doc, Range::new(at, at));
        assert_eq!(actions.len(), 1, "{field}");
        let action = &actions[0];
        assert_eq!(action.kind.as_deref(), Some("quickfix"));
        assert!(action.title.contains(new));
        assert!(!action.preferred);
        let edit = &action.edits[0].1[0];
        assert_eq!(edit.range, h.diagnostics(&doc)[0].range);
        assert_eq!(edit.text, new);
        doc.text = replace(&doc, edit.range, &edit.text);
        assert!(doc.text.contains(" # keep\r\n"));
        assert!(h.diagnostics(&doc).is_empty());
    }
    m.set_locale("zh-CN");
    let (doc, at) = at_caret("services: {api: {depends_on: [cah|ce]}, cache: {}}");
    assert!(
        h.code_actions(&doc, Range::new(at, at))[0]
            .title
            .contains("改为")
    );
}

#[test]
fn a_missing_volume_or_network_can_be_declared_without_reformatting_yaml() {
    let m = project();
    let mut h = Helper::default();
    for (sample, expected, title) in [
        (
            "services:\n  db:\n    volumes: ['pgd|ata:/data:ro'] # keep\n",
            "services:\n  db:\n    volumes: ['pgdata:/data:ro'] # keep\nvolumes:\n  pgdata: {}\n",
            "Declare volume pgdata",
        ),
        (
            "\u{feff}services:\r\n  api: {networks: [front|end]} # 🌐",
            "\u{feff}services:\r\n  api: {networks: [frontend]} # 🌐\r\nnetworks:\r\n  frontend: {}",
            "Declare network frontend",
        ),
        (
            "services:\n  app:\n    volumes: [{type: volume, source: cac|he, target: /tmp}]\nvolumes: # here\n    # remote\n    data: {external: true}\n",
            "services:\n  app:\n    volumes: [{type: volume, source: cache, target: /tmp}]\nvolumes: # here\n    cache: {}\n    # remote\n    data: {external: true}\n",
            "Declare volume cache",
        ),
        (
            "networks:\r\n  other: {}\r\nservices: {proxy: {networks: {in|ternal: {}}}}\r\n",
            "networks:\r\n  internal: {}\r\n  other: {}\r\nservices: {proxy: {networks: {internal: {}}}}\r\n",
            "Declare network internal",
        ),
    ] {
        let (mut doc, at) = at_caret(sample);
        assert_eq!(h.diagnostics(&doc).len(), 1);
        let actions = h.code_actions(&doc, Range::new(at, at));
        assert_eq!(actions.len(), 1, "{sample}");
        let action = &actions[0];
        assert_eq!(action.title, title);
        assert!(!action.preferred);
        let edit = &action.edits[0].1[0];
        assert_eq!(edit.range.start, edit.range.end);
        doc.text = replace(&doc, edit.range, &edit.text);
        assert_eq!(doc.text, expected);
        assert!(h.diagnostics(&doc).is_empty());
    }
    m.set_locale("zh-CN");
    let (doc, at) = at_caret("services: {db: {volumes: ['stor|e:/data']}}");
    assert!(
        h.code_actions(&doc, Range::new(at, at))[0]
            .title
            .contains("声明")
    );
}

#[test]
fn declarations_are_never_inferred_for_external_data_or_ambiguous_names() {
    let _m = project();
    for sample in [
        "services: {api: {secrets: [pas|sword]}}",
        "services: {api: {configs: [set|tings]}}",
        "services: {api: {networks: [ba|ck]}}\nnetworks:\n  pack: {}\n  bank: {}",
        "services: {api: {volumes: ['${STO|RE}:/data']}}",
        "services: {api: {volumes: ['./st|ore:/data']}}",
        "services: {api: {volumes: [&v 'st|ore:/data']}}",
        "services: {api: {networks: [fr|ont]}}\nnetworks: &shared\n  other: {}",
        "services: {api: {networks: [fr|ont]}}\nnetworks: {other: {}}",
        "services: {api: {networks: [fr|ont], network_mode: host}}",
        "services: {api: {networks: [fr|ont]}}\n...",
        "include: [base.yml]\nservices: {api: {networks: [fr|ont]}}",
        "services: {api: {networks: [fr|ont], profiles: [dev]}}",
        "services: {api: {volumes: ['-ds|t:/data']}}",
    ] {
        let (doc, at) = at_caret(sample);
        assert!(
            Helper::default()
                .code_actions(&doc, Range::new(at, at))
                .is_empty(),
            "{sample}"
        );
    }
}

#[test]
fn correcting_a_wait_condition_preserves_quoting_and_never_chooses_a_different_policy() {
    let _m = project();
    let mut h = Helper::default();
    for (wrong, right) in [
        ("healthy", "service_healthy"),
        ("servcie_started", "service_started"),
        (
            "service_completed_succesfully",
            "service_completed_successfully",
        ),
    ] {
        let (mut doc, at) = at_caret(&format!(
            "services:\r\n  api: {{depends_on: {{db: {{condition: '|{wrong}', required: false}}}}}} # keep\r\n  db: {{}}",
        ));
        let fixes = h.code_actions(&doc, Range::new(at, at));
        assert_eq!(fixes.len(), 1);
        assert!(!fixes[0].preferred);
        let edit = &fixes[0].edits[0].1[0];
        assert_eq!(edit.range, h.diagnostics(&doc)[0].range);
        assert_eq!(edit.text, right);
        let fixed = replace(&doc, edit.range, &edit.text);
        assert_eq!(fixed, doc.text.replace(wrong, right));
        doc.text = fixed;
        assert!(h.diagnostics(&doc).is_empty());
    }
    for condition in [
        "ready",
        "service",
        "1",
        "&shared healthy",
        "'${WHEN}'",
        "'health\\ny'",
    ] {
        let (doc, at) = at_caret(&format!(
            "services: {{api: {{depends_on: {{db: {{condition: |{condition}}}}}}}, db: {{}}}}"
        ));
        assert!(h.code_actions(&doc, Range::new(at, at)).is_empty());
    }
    let (doc, at) = at_caret(
        "services: {api: {depends_on: {db: {condition: |healthy}}}, db: {healthcheck: {disable: true}}}",
    );
    assert!(h.code_actions(&doc, Range::new(at, at)).is_empty());
}

#[test]
fn never_suggest_an_ambiguous_or_unsafe_reference_edit() {
    let _m = project();
    for sample in [
        "services: {api: {depends_on: [dat|a]}, date: {}, data1: {}}",
        "services: {api: {depends_on: [d|b]}, db2: {}}",
        "services: {api: {depends_on: [api|s]}}",
        "services: {api: {depends_on: [cac|he, cahce]}, cache: {}}",
        "services: {api: {depends_on: [cache, cah|ce]}, cache: {}}",
        "services: {api: {depends_on: [aut|h]}, auth1: {profiles: [dev]}}",
        "services: {api: {depends_on: {cah|ce: {condition: service_healthy}}}, cache: {healthcheck: {disable: true}}}",
        "services: {api: {depends_on: [cah|ce]}, cache: {depends_on: {db: {condition: service_healthy}}}, db: {healthcheck: {disable: true}}}",
        "services: {api: {depends_on: [dat|a]}, date: {}, data1: {profiles: [test]}}",
        "services: {api: {depends_on: [cah|ce]}, cache: {depends_on: [api]}}",
        "services: {api: {depends_on: [cah|ce]}, cache: {links: [web]}, web: {depends_on: [api]}}",
        "services: {api: {depends_on: [cah|ce]}, cache: {depends_on: {web: {condition: service_started, required: false}}}, web: {profiles: [dev], depends_on: [api]}}",
        "services: {api: {depends_on: [oth|er]}, auth1: {}}",
        "services: {api: {depends_on: [&a ca|hce]}, cache: {}}",
        "services: {api: {depends_on: &all [ca|hce]}, cache: {}}",
        "services: {api: {networks: [lan|n, lan]}, cache: {}}\nnetworks: {lan: {}}",
        "services: {api: {depends_on: [\"ca|h\\x63e\"]}, cache: {}}",
        "include: [base.yml]\nservices: {api: {depends_on: [ca|hce]}, cache: {}}",
    ] {
        let (doc, at) = at_caret(sample);
        assert!(
            Helper::default()
                .code_actions(&doc, Range::new(at, at))
                .is_empty(),
            "{sample}"
        );
    }
}

#[test]
fn manual_review_uses_only_project_relative_names_and_safe_fields() {
    let m = project();
    let mut h = Helper::default();
    let first = refresh(&mut h, &m);
    assert_eq!(
        first["files"],
        json!(["compose.yaml", "deploy/docker-compose.yml"])
    );
    assert_eq!(first["stack"]["issues"].as_array().unwrap().len(), 2);
    assert_eq!(first["stack"]["services"].as_array().unwrap().len(), 5);
    for value in [
        "/shop/",
        "private",
        "DATABASE_PASSWORD",
        "nginx:alpine",
        "MONITOR_PORT",
    ] {
        assert!(!first.to_string().contains(value));
    }
    let preview = send(
        &mut h,
        &m,
        json!({"action":"profile", "revision":first["revision"],"profile":"dev"}),
    );
    assert_eq!(preview["stack"]["services"].as_array().unwrap().len(), 6);
    assert!(!preview.to_string().contains("MONITOR_PORT"));
    assert!(preview.to_string().contains("\"variable\":true"));
    let switched = send(
        &mut h,
        &m,
        json!({"action":"file","revision":preview["revision"],"index":1}),
    );
    assert_eq!(switched["stack"]["total"], 1);
    assert_eq!(switched["stack"]["profile"], "");
    assert_eq!(refresh(&mut h, &m)["file"], 1);
}

#[test]
fn service_details_navigate_named_resources_and_never_copy_file_or_mount_paths() {
    let m = project();
    m.add_file("compose.yaml",
        "services:\n  web:\n    volumes: ['./hidden:/srv', 'assets:/public:ro']\n    networks: [frontend]\n    configs: [routing]\n    secrets: [{source: auth, target: hidden-target}]\nvolumes: {assets: {}}\nnetworks: {frontend: {}}\nconfigs: {routing: {file: /hidden/config}}\nsecrets: {auth: {file: /hidden/key}}\n");
    let mut h = Helper::default();
    let page = refresh(&mut h, &m);
    assert!(!page.to_string().contains("hidden"));
    assert!(!page.to_string().contains("/public"));
    let refs = page["stack"]["services"][0]["resources"]
        .as_array()
        .unwrap();
    assert_eq!(refs.len(), 4);
    for (index, (section, name)) in [
        ("volumes", "assets"),
        ("networks", "frontend"),
        ("configs", "routing"),
        ("secrets", "auth"),
    ]
    .iter()
    .enumerate()
    {
        let item = &refs[index];
        assert_eq!(item["section"], *section);
        assert_eq!(item["name"], *name);
        assert_eq!(item["at"]["line"], index + 7);
        assert_eq!(
            send(
                &mut h,
                &m,
                json!({"action":"open","revision":page["revision"],"index":item["at"]["id"]})
            )["opened"],
            true
        );
        assert_eq!(m.opened_locations()[index].1 as usize, index + 6);
    }
}

#[test]
fn selected_file_commands_reveal_the_same_document_in_the_view() {
    let m = project();
    m.open_editor("/shop/compose.yaml", "yaml", SHOP, &[]);
    m.select_paths(&["/shop/deploy/docker-compose.yml"]);
    let mut h = Helper::default();
    assert_eq!(h.run_command("show", &m.invocation(), None).unwrap(), None);
    assert_eq!(m.revealed_views(), ["stack"]);
    assert_eq!(refresh(&mut h, &m)["file"], 1);
    // A normal refresh keeps the user's choice. An explicit editor command follows the caret.
    assert_eq!(refresh(&mut h, &m)["file"], 1);
    m.select_paths(&[]);
    h.run_command("show", &m.invocation(), None).unwrap();
    assert_eq!(refresh(&mut h, &m)["file"], 0);
}

#[test]
fn newly_opened_sidebar_prefers_the_active_project_compose_file() {
    let m = project();
    m.open_editor("/shop/deploy/docker-compose.yml", "yaml", SIMPLE, &[]);
    assert_eq!(refresh(&mut Helper::default(), &m)["file"], 1);
    m.open_editor("/other/compose.yml", "yaml", SIMPLE, &[]);
    let page = refresh(&mut Helper::default(), &m);
    assert_eq!(page["file"], 0);
    assert!(!page.to_string().contains("/other"));
}

#[test]
fn invalid_indices_untrusted_paths_stale_documents_and_project_changes_never_open() {
    let m = project();
    let mut h = Helper::default();
    let first = refresh(&mut h, &m);
    let at = &first["stack"]["issues"][0]["at"]["id"];
    let open = json!({"action":"open","revision":first["revision"],"index":at});
    assert_eq!(send(&mut h, &m, open.clone())["opened"], true);
    assert_eq!(
        m.opened_locations(),
        [("/shop/compose.yaml".to_string(), 12, 20)]
    );
    for value in [
        json!({"action":"open","revision":1,"index":0,"path":"/shop/.env"}),
        json!({"action":"open","revision":1,"index":-1}),
        json!({"action":"file","revision":1,"index":"../other.yaml"}),
        json!({"action":"open","revision":1,"index":0,"line":100}),
    ] {
        h.handle(
            "stack",
            ViewEvent::Message(value.to_string()),
            &m.invocation(),
        )
        .unwrap();
    }
    m.add_file("compose.yaml", SIMPLE);
    assert_eq!(send(&mut h, &m, open.clone())["error"], "changed");
    refresh(&mut h, &m);
    assert_eq!(send(&mut h, &m, open)["error"], "stale");
    assert_eq!(
        send(
            &mut h,
            &m,
            json!({"action":"open","revision":2,"index":500})
        )["error"],
        "stale"
    );
    m.set_project_root(Some("/other"));
    assert_eq!(
        send(&mut h, &m, json!({"action":"open","revision":2,"index":0}))["error"],
        "stale"
    );
    assert_eq!(m.opened_locations().len(), 1);
}

#[test]
fn empty_projects_permission_failures_and_yaml_problems_are_distinct() {
    let mut h = Helper::default();
    let m = MockHost::install().with_capabilities(&[]);
    m.set_project_root(Some("/example"));
    assert_eq!(refresh(&mut h, &m)["error"], "read");
    let m = m.with_capabilities(&["project.read"]);
    assert_eq!(refresh(&mut h, &m)["files"], json!([]));
    m.add_file("compose.yml", "services: [invalid\n");
    assert_eq!(refresh(&mut h, &m)["problem"], "invalid");
    m.add_file("compose.yml", "name: demo");
    assert_eq!(refresh(&mut h, &m)["problem"], "noServices");
    m.add_file("compose.yml", "a: 1\n---\nb: 2");
    assert_eq!(refresh(&mut h, &m)["problem"], "multiple");
    m.add_file("compose.yml", &"x".repeat(yaml::MAX_BYTES + 1));
    assert_eq!(refresh(&mut h, &m)["problem"], "limit");
    m.set_project_root(None);
    assert_eq!(refresh(&mut h, &m)["error"], "project");
}
