//! Optional developer checks. No process or filesystem imports in the WASM plugin.
use crate::{checks::review, compose::Stack};
use serde_json::{Value, json};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};

/// Only feed synthetic input to `config`. Never pass paths or external samples to Docker.
fn config(text: &str, profile: &str) -> Result<Value, String> {
    let mut command = Command::new("docker");
    command
        .args([
            "compose",
            "-p",
            "helper-test",
            "--env-file",
            "/dev/null",
            "-f",
            "-",
        ])
        .env_remove("COMPOSE_PROFILES")
        .env("DOCKER_HOST", "unix:///nonexistent-helper-test.sock");
    if !profile.is_empty() {
        command.args(["--profile", profile]);
    }
    let mut child = command
        .args(["config", "--format", "json"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    let result = child.wait_with_output().unwrap();
    if result.status.success() {
        Ok(serde_json::from_slice(&result.stdout).unwrap())
    } else {
        Err(String::from_utf8_lossy(&result.stderr).into_owned())
    }
}

#[test]
#[ignore = "requires Docker Compose CLI; config only"]
fn compose_config_reference() {
    let input = r#"
services:
  app:
    image: example
    ports:
      - "8080:80"
      - "127.0.0.1:5000:3000"
      - "[::1]:8053:53/udp"
      - {target: 7777, published: '7000-7010', protocol: tcp}
      - "6379"
    links: [db:primary]
    depends_on:
      cache: {condition: service_healthy, required: false}
  db: {image: example}
  cache: {image: example, profiles: [dev]}
  client: {image: example, network_mode: 'service:db'}
"#;
    let stack = Stack::read("compose.yaml", input).unwrap();
    for profile in ["", "dev"] {
        let expected = config(input, profile).unwrap();
        let report = review(&stack, profile, false);
        assert!(report.issues.is_empty());
        assert_eq!(
            report.levels.keys().collect::<Vec<_>>(),
            expected["services"]
                .as_object()
                .unwrap()
                .keys()
                .collect::<Vec<_>>()
        );
        for (name, s) in &stack.services {
            if !s.active(profile) {
                continue;
            }
            let service = &expected["services"][name];
            for dep in &s.dependencies {
                assert_eq!(
                    service["depends_on"][&dep.name]["required"],
                    json!(dep.required)
                );
            }
            for port in &s.ports {
                let b = port.binding.as_ref().unwrap();
                let target = b.target.to_string().parse::<u16>().unwrap();
                let item = service["ports"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|p| p["target"] == target)
                    .unwrap();
                assert_eq!(item["protocol"], b.protocol);
                assert_eq!(item["published"], json!(b.published.map(|p| p.to_string())));
                assert_eq!(item["host_ip"], json!(b.ip));
            }
        }
    }
    for (fields, extra, issue, reason) in [
        (
            "depends_on: [missing]",
            "",
            "missing-service",
            "undefined service",
        ),
        (
            "depends_on: {missing: {condition: service_started, required: false}}",
            "",
            "missing-service",
            "undefined service",
        ),
        (
            "depends_on: [db]",
            "  db: {image: example, profiles: [dev]}",
            "inactive-service",
            "undefined service",
        ),
        (
            "depends_on: [db]",
            "  db: {image: example, depends_on: [app]}",
            "dependency-cycle",
            "cycle",
        ),
        (
            "depends_on: {db: {condition: healthy}}",
            "  db: {image: example}",
            "invalid-condition",
            "service_healthy",
        ),
        (
            "depends_on: {db: {required: true}}",
            "  db: {image: example}",
            "invalid-condition",
            "missing property 'condition'",
        ),
        (
            "depends_on: {db: {condition: service_started, required: maybe}}",
            "  db: {image: example}",
            "invalid-required",
            "invalid boolean",
        ),
        (
            "depends_on: [db, db]",
            "  db: {image: example}",
            "duplicate-dependency",
            "are equal",
        ),
        (
            "volumes: [store:/data]",
            "",
            "missing-resource",
            "undefined volume",
        ),
        (
            "networks: [frontend]",
            "\nnetworks:\n  other: {}",
            "missing-resource",
            "undefined network",
        ),
        (
            "networks: [default], network_mode: host",
            "",
            "network-mode",
            "mutually exclusive",
        ),
        ("ports: ['90000:80']", "", "invalid-port", "hostPort"),
        ("ports: ['8080:80-81']", "", "invalid-port", "ranges"),
        (
            "ports: ['8080:80/http']",
            "",
            "invalid-port",
            "invalid proto",
        ),
    ] {
        let text = format!("services:\n  app: {{image: example, {fields}}}\n{extra}\n");
        let err = config(&text, "").unwrap_err();
        assert!(err.contains(reason), "{err}");
        let stack = Stack::read("compose.yaml", &text).unwrap();
        let report = review(&stack, "", false);
        assert_eq!(report.issues[0].code, issue);
        if issue == "missing-resource" {
            use openidea_plugin::{mock::MockHost, providers::Document, text::offset};
            let _m = MockHost::install();
            let doc = Document {
                path: "compose.yaml".into(),
                text,
                ..Default::default()
            };
            let action = crate::editor::fix(&doc, report.issues[0].range).unwrap();
            let edit = &action.edits[0].1[0];
            assert_eq!(edit.range.start, edit.range.end);
            let mut fixed = doc.text;
            fixed.insert_str(offset(&fixed, edit.range.start).unwrap(), &edit.text);
            config(&fixed, "").expect("Compose must accept the suggested declaration");
        }
    }
}

#[test]
#[ignore = "set COMPOSE_SAMPLES to a checkout of docker/awesome-compose"]
fn public_examples() {
    let directory = std::env::var("COMPOSE_SAMPLES").unwrap();
    let mut counts = (0, 0, 0, 0);
    for entry in std::fs::read_dir(Path::new(&directory)).unwrap() {
        let dir = entry.unwrap();
        if !dir.file_type().unwrap().is_dir() {
            continue;
        }
        for name in [
            "compose.yaml",
            "compose.yml",
            "docker-compose.yml",
            "docker-compose.yaml",
        ] {
            let path = dir.path().join(name);
            if !path.is_file() || path.is_symlink() {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let stack =
                Stack::read(name, &text).unwrap_or_else(|e| panic!("{}: {e:?}", path.display()));
            let report = review(&stack, "", false);
            counts.0 += 1;
            counts.1 += stack.services.len();
            for s in stack.services.values() {
                counts.2 += s.ports.len();
                counts.3 += s.dependencies.len();
            }
            assert!(
                report.issues.is_empty(),
                "{}: unexpected warning {}",
                path.display(),
                report.issues[0].code
            );
        }
    }
    eprintln!(
        "{} files, {} services, {} port mappings, {} dependencies",
        counts.0, counts.1, counts.2, counts.3
    );
    // docker/awesome-compose at 2fee7d3e736cd8a6576bdbc8ac8b85508b5f5959.
    assert_eq!(counts, (39, 81, 67, 26));
}
