use crate::compose::{DependencyProblem, Service, Stack};
use crate::ports::{Binding, Problem};
use openidea_plugin::Range;
use std::collections::BTreeMap;

const LIMIT: usize = 100;

pub struct Issue {
    pub owner: String,
    pub range: Range,
    pub code: &'static str,
    pub message: String,
    pub other: Option<(String, Range)>,
}

#[derive(Default)]
pub struct Review {
    /// The earliest dependency layer. None means the order cannot be resolved.
    pub levels: BTreeMap<String, Option<u16>>,
    pub issues: Vec<Issue>,
    pub limited: bool,
}

impl Review {
    fn warn(
        &mut self,
        owner: &str,
        range: Range,
        code: &'static str,
        message: String,
        other: Option<(&str, Range)>,
    ) {
        if self.issues.len() == LIMIT {
            self.limited = true;
            return;
        }
        self.issues.push(Issue {
            owner: owner.to_owned(),
            range,
            code,
            message,
            other: other.map(|(name, at)| (name.to_owned(), at)),
        });
    }

    fn visit<'a>(
        &mut self,
        stack: &'a Stack,
        name: &'a str,
        profile: &str,
        path: &mut Vec<&'a str>,
        zh: bool,
    ) -> Option<u16> {
        if let Some(level) = self.levels.get(name) {
            return *level;
        }
        path.push(name);
        let mut level = (!stack.services[name].unresolved_dependency).then_some(1);
        for dep in &stack.services[name].dependencies {
            if let Some(problem) = dep.problem {
                level = None;
                match problem {
                    DependencyProblem::Duplicate(first) => {
                        self.warn(
                            name,
                            dep.range,
                            "duplicate-dependency",
                            if zh {
                                format!("请在 {name} 的 depends_on 列表中只保留一个 {}。", dep.name)
                            } else {
                                format!("List {} only once in {name}’s depends_on.", dep.name)
                            },
                            Some((name, first)),
                        );
                        continue;
                    }
                    DependencyProblem::Required(range) => {
                        self.warn(
                            name,
                            range,
                            "invalid-required",
                            if zh {
                                "请将 required 设置为 true 或 false。"
                            } else {
                                "Set required to true or false."
                            }
                            .into(),
                            None,
                        );
                    }
                    // A base file may supply the wait condition for an override.
                    DependencyProblem::MissingCondition if stack.partial => {}
                    DependencyProblem::MissingCondition | DependencyProblem::Condition { .. } => {
                        let at = if let DependencyProblem::Condition { range, .. } = problem {
                            range
                        } else {
                            dep.range
                        };
                        self.warn(name, at, "invalid-condition", if zh {
                            "请将 condition 设置为 service_started、service_healthy 或 service_completed_successfully。"
                        } else {
                            "Set condition to service_started, service_healthy or service_completed_successfully."
                        }.into(), None);
                    }
                }
            }
            let target = dep.name.as_str();
            let Some(service) = stack.services.get(target) else {
                // Compose validates that optional dependencies exist before filtering profiles.
                level = None;
                if !stack.partial {
                    self.warn(name, dep.range, "missing-service", if zh {
                        format!("找不到服务 {target}。请检查名称或在 services 下定义它。")
                    } else {
                        format!("No service named {target}. Check the spelling or add it under services.")
                    }, None);
                }
                continue;
            };
            let other = Some((target, service.range));
            if !service.active(profile) {
                if dep.required != Some(false) {
                    level = None;
                    if dep.required.is_none() || service.variable_profile {
                        continue;
                    }
                    let profiles = service.profiles.join(", ");
                    self.warn(
                        name,
                        dep.range,
                        "inactive-service",
                        if zh {
                            format!(
                                "{name} 依赖未启用的 {target}。请启用以下配置之一：{profiles}。"
                            )
                        } else {
                            format!(
                                "{name} needs {target}. Enable one of these profiles: {profiles}."
                            )
                        },
                        other,
                    );
                }
                continue;
            }
            if dep.wait == "healthy" && service.health_disabled && dep.required == Some(true) {
                level = None;
                self.warn(name, dep.range, "healthcheck-disabled", if zh {
                    format!("{name} 等待 {target} 健康，但其健康检查已禁用。请启用健康检查或更改 condition。")
                } else {
                    format!("{name} waits for {target} to be healthy, but its health check is disabled. Enable it or change the condition.")
                }, other);
            }
            if let Some(first) = path.iter().position(|&n| n == target) {
                level = None;
                let cycle = &path[first..];
                let chain = if cycle.len() > 6 {
                    format!("{target} → … → {name}")
                } else {
                    cycle.join(" → ")
                };
                self.warn(name, dep.range, "dependency-cycle", if zh {
                    format!("循环依赖：{chain} → {target}。请移除其中一个依赖。")
                } else {
                    format!("Dependency cycle: {chain} → {target}. Remove one of these dependencies.")
                }, other);
                continue;
            }
            let upstream = self.visit(stack, target, profile, path, zh);
            level = level.zip(upstream).map(|(a, b)| a.max(b + 1));
        }
        path.pop();
        self.levels.insert(name.to_string(), level);
        level
    }

    fn check_service(&mut self, stack: &Stack, name: &str, service: &Service, zh: bool) {
        if let Some(range) = service.network_mode {
            if service.has_networks {
                self.warn(name, range, "network-mode", if zh {
                    "不能同时设置 network_mode 和 networks。请移除其中一个。"
                } else {
                    "Choose either network_mode or networks. Compose rejects a service with both."
                }.into(), None);
            }
            if service.host_network && !service.ports.is_empty() {
                self.warn(name, range, "host-network-ports", if zh {
                    "主机网络模式会直接使用主机端口。请移除 ports 或更改 network_mode。"
                } else {
                    "Host networking already uses the host’s ports. Remove ports or change network_mode."
                }.into(), None);
            }
        }
        if !stack.partial {
            for item in &service.resources {
                if stack.resource(item).is_none() {
                    self.warn(
                        name,
                        item.range,
                        "missing-resource",
                        if zh {
                            format!(
                                "请在顶层 {} 下定义 {} 或更正引用。",
                                item.section, item.name
                            )
                        } else {
                            format!(
                                "Declare {} under top-level {} or correct the reference.",
                                item.name, item.section
                            )
                        },
                        None,
                    );
                }
            }
        }
    }
}

fn invalid_port(problem: Problem, zh: bool) -> &'static str {
    match (problem, zh) {
        (Problem::Number, false) => {
            "Use a port from 1 to 65535 or an ascending range. Omit the host port for automatic allocation."
        }
        (Problem::Number, true) => {
            "请使用 1 到 65535 之间的端口或升序范围。省略主机端口可自动分配。"
        }
        (Problem::Width, false) => {
            "Use equally sized port ranges in short syntax, or a single target port."
        }
        (Problem::Width, true) => "请在简写格式中使用相同长度的端口范围，或使用单个目标端口。",
        (Problem::Address, false) => "Use an IPv4 or IPv6 address for the host binding.",
        (Problem::Address, true) => "请为主机绑定指定 IPv4 或 IPv6 地址。",
        (Problem::Protocol, false) => "Check the port protocol. For example, use tcp or udp.",
        (Problem::Protocol, true) => "请检查端口协议，例如 tcp 或 udp。",
        (Problem::Variable, _) => unreachable!(),
    }
}

pub fn review(stack: &Stack, profile: &str, zh: bool) -> Review {
    let mut result = Review::default();
    let mut names = BTreeMap::new();
    let mut ports: Vec<(&str, Range, &Binding)> = vec![];
    let mut active: Vec<_> = stack
        .services
        .iter()
        .filter(|(_, s)| s.active(profile))
        .collect();
    active.sort_by_key(|(_, s)| s.range);
    for (name, service) in active {
        result.visit(stack, name, profile, &mut vec![], zh);
        result.check_service(stack, name, service, zh);
        if let Some((container, range)) = &service.container {
            if let Some(&(other, at)) = names.get(container) {
                result.warn(name, *range, "container-name", if zh {
                    format!("{other} 和 {name} 的容器名称相同。请重命名或移除 container_name。")
                } else {
                    format!("{other} and {name} use the same container name. Rename it or remove container_name.")
                }, Some((other, at)));
            } else {
                names.insert(container, (name.as_str(), *range));
            }
        }
        for port in &service.ports {
            let current = match &port.binding {
                Err(Problem::Variable) => continue,
                Err(problem) => {
                    result.warn(
                        name,
                        port.range,
                        "invalid-port",
                        invalid_port(*problem, zh).into(),
                        None,
                    );
                    continue;
                }
                Ok(b) if b.published.is_none() || b.pool() || service.host_network => continue,
                Ok(b) => b,
            };
            for &(other, at, previous) in &ports {
                if other == name && current == previous {
                    continue;
                }
                if let Some(number) = current.overlaps(previous) {
                    let protocol = &current.protocol;
                    let message = match (zh, name == other) {
                        (true, false) => format!(
                            "{other} 和 {name} 都发布主机端口 {number}/{protocol}。请更改其中一个主机端口。"
                        ),
                        (true, true) => format!(
                            "{name} 重复发布主机端口 {number}/{protocol}。请更改其中一个主机端口。"
                        ),
                        (false, false) => format!(
                            "{other} and {name} both publish {number}/{protocol}. Change one host port."
                        ),
                        (false, true) => format!(
                            "{name} publishes {number}/{protocol} twice. Change one host port."
                        ),
                    };
                    result.warn(name, port.range, "host-port", message, Some((other, at)));
                    break;
                }
            }
            ports.push((name, port.range, current));
        }
    }
    result.issues.sort_by_key(|issue| issue.range);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(text: &str) -> Stack {
        Stack::read("compose.yml", &format!("services:\n{text}")).unwrap()
    }

    fn codes(review: &Review) -> Vec<&'static str> {
        review.issues.iter().map(|i| i.code).collect()
    }

    #[test]
    fn sorts_independent_branches_by_longest_prerequisite_chain() {
        let app = stack(
            "  web: {depends_on: [cache, api]}\n  api: {depends_on: [db]}\n  db: {}\n  cache: {}",
        );
        let r = review(&app, "", false);
        assert!(r.issues.is_empty());
        assert_eq!(r.levels["cache"], Some(1));
        assert_eq!(r.levels["api"], Some(2));
        assert_eq!(r.levels["web"], Some(3));
    }

    #[test]
    fn cycles_and_unresolvable_dependencies_never_get_a_start_order() {
        let app = stack(
            "  a: {depends_on: [b]}\n  b: {network_mode: 'service:a'}\n  c: {depends_on: [a]}\n  d: {depends_on: [d]}\n  e: {links: [api]}\n  ok: {}",
        );
        let r = review(&app, "", false);
        assert_eq!(
            codes(&r),
            ["dependency-cycle", "dependency-cycle", "missing-service"]
        );
        assert!(r.issues[0].message.contains("a → b → a"));
        assert_eq!(r.levels["ok"], Some(1));
        for n in ["a", "b", "c", "d", "e"] {
            assert_eq!(r.levels[n], None);
        }
    }

    #[test]
    fn treats_optional_missing_and_profile_dependencies_separately() {
        let app = stack(
            "  web:\n    depends_on:\n      cache: {condition: service_started, required: false}\n      db: {condition: service_started}\n  db: {profiles: [dev]}\n  cache: {profiles: [test]}",
        );
        let r = review(&app, "", false);
        assert_eq!(codes(&r), ["inactive-service"]);
        assert_eq!(r.levels["web"], None);
        assert!(review(&app, "dev", false).issues.is_empty());
        let all = review(&app, "*", false);
        assert_eq!(all.levels["web"], Some(2));
        assert_eq!(all.levels.len(), 3);
        let absent =
            stack("  web: {depends_on: {typo: {condition: service_started, required: false}}}");
        assert_eq!(codes(&review(&absent, "", false)), ["missing-service"]);
    }

    #[test]
    fn does_not_assume_health_checks_are_absent_from_an_image() {
        let app = stack(
            "  web:\n    depends_on:\n      a: {condition: service_healthy}\n      b: {condition: service_healthy}\n      c: {condition: service_healthy}\n  a: {image: db}\n  b: {healthcheck: {disable: true}}\n  c: {healthcheck: {test: [NONE]}}",
        );
        assert_eq!(
            codes(&review(&app, "", false)),
            ["healthcheck-disabled", "healthcheck-disabled"]
        );
    }

    #[test]
    fn both_sides_of_conflicts_are_navigable_and_scope_respects_profiles() {
        let app = stack(
            "  web: {ports: ['8080:80'], container_name: shared}\n  api:\n    profiles: [dev]\n    ports: [{target: 90, published: '8080'}]\n    container_name: shared",
        );
        assert!(review(&app, "", false).issues.is_empty());
        let r = review(&app, "dev", false);
        assert_eq!(codes(&r), ["host-port", "container-name"]);
        assert_eq!(r.issues[0].owner, "api");
        assert_eq!(r.issues[0].range.start.line, 4);
        assert_eq!(r.issues[0].other.as_ref().unwrap().1.start.line, 1);
        assert!(
            review(&app, "*", true).issues[0]
                .message
                .contains("主机端口")
        );
    }

    #[test]
    fn checks_network_mode_volumes_and_invalid_ports() {
        let app = stack(
            "  app:\n    network_mode: host\n    networks: [private]\n    ports: ['90000:80']\n    volumes: [store:/data]\n    secrets: [token]",
        );
        assert_eq!(
            codes(&review(&app, "", false)),
            [
                "network-mode",
                "host-network-ports",
                "missing-resource",
                "invalid-port",
                "missing-resource",
                "missing-resource"
            ]
        );
    }

    #[test]
    fn avoids_false_missing_references_in_fragments_and_includes() {
        let sample = "services:\n  web: {depends_on: [remote], networks: [external]}";
        for (file, prefix) in [
            ("docker-compose.override.yml", ""),
            ("compose.yml", "include: [base.yml]\n"),
        ] {
            let app = Stack::read(file, &format!("{prefix}{sample}")).unwrap();
            assert!(app.partial);
            assert!(review(&app, "", false).issues.is_empty());
        }
    }

    #[test]
    fn variable_ports_and_duplicate_entries_are_not_fixed_conflicts() {
        let app = stack(
            "  app: {ports: ['8080:80', '8080:80', '${PORT:-8080}:8080', '8080-8090:8080', '8080:80/udp']}",
        );
        assert!(review(&app, "", false).issues.is_empty());
    }

    #[test]
    fn never_guess_profiles_or_start_order_from_environment_variables() {
        let app = stack(
            "  web: {ports: ['8080:80'], depends_on: ['${CACHE}']}\n  api: {profiles: ['${PROFILE}'], ports: ['8080:90']}\n  cli: {depends_on: [api]}\n  db: {network_mode: '${NET}', networks: [default]}",
        );
        let r = review(&app, "", false);
        assert!(app.dynamic);
        assert!(r.issues.is_empty());
        assert!(!r.levels.contains_key("api"));
        assert_eq!(r.levels["web"], None);
        assert_eq!(r.levels["cli"], None);
        assert_eq!(codes(&review(&app, "*", false)), ["host-port"]);
    }

    #[test]
    fn variable_dependency_options_do_not_imply_optional_or_started() {
        let app = stack(
            "  api: {depends_on: {db: {required: '${DB_REQUIRED}', condition: service_healthy}}}\n  db: {profiles: [prod], healthcheck: {disable: true}}\n  worker: {depends_on: {api: {condition: '${WHEN}'}}}",
        );
        assert!(app.dynamic);
        let r = review(&app, "", false);
        assert!(r.issues.is_empty());
        assert_eq!(r.levels["api"], None);
        assert_eq!(r.levels["worker"], None);
        let all = review(&app, "*", false);
        assert_eq!(all.levels["worker"], Some(3));
        assert!(all.issues.is_empty());
        assert_eq!(app.services["worker"].dependencies[0].wait, "variable");
    }

    #[test]
    fn reports_an_explicit_invalid_wait_condition_at_its_value() {
        let app =
            stack("  web:\n    depends_on:\n      db: {condition: healthy}\n  db: {image: db}");
        let r = review(&app, "", false);
        assert_eq!(codes(&r), ["invalid-condition"]);
        assert!(r.issues[0].message.contains("service_healthy"));
        assert_eq!(r.issues[0].range.start.line, 3);
        assert_eq!(r.issues[0].range.start.character, 22);
        assert_eq!(r.levels["web"], None);
    }

    #[test]
    fn catches_incomplete_dependency_options_without_guessing_in_overrides() {
        for (options, problem) in [
            ("{}", "invalid-condition"),
            ("{required: false}", "invalid-condition"),
            ("{condition: null}", "invalid-condition"),
            (
                "{condition: service_started, required: maybe}",
                "invalid-required",
            ),
            (
                "{condition: service_started, required: 1}",
                "invalid-required",
            ),
        ] {
            let app = stack(&format!(
                "  api: {{depends_on: {{db: {options}}}}}\n  db: {{}}"
            ));
            let report = review(&app, "", false);
            assert_eq!(codes(&report), [problem], "{options}");
            assert_eq!(report.levels["api"], None);
            assert!(!app.dynamic);
        }
        let overlay = Stack::read(
            "compose.override.yml",
            "services: {api: {depends_on: {db: {required: false}}}, db: {}}",
        )
        .unwrap();
        assert!(review(&overlay, "", false).issues.is_empty());
    }

    #[test]
    fn repeated_list_dependency_links_to_the_original_entry() {
        let app = stack("  api: {depends_on: [db, db]}\n  db: {}");
        let r = review(&app, "", false);
        assert_eq!(codes(&r), ["duplicate-dependency"]);
        let issue = &r.issues[0];
        let (owner, previous) = issue.other.as_ref().unwrap();
        assert_eq!(owner, "api");
        assert_eq!(previous.start.character + 4, issue.range.start.character);
        assert_eq!(
            app.definition(issue.range.start),
            Some(app.services["db"].range)
        );
        let app = stack("  api: {depends_on: [db], links: ['db:primary']}\n  db: {}");
        assert!(review(&app, "", false).issues.is_empty());
    }

    #[test]
    fn long_cycles_leave_room_to_read_the_warning_in_the_editor() {
        let mut services = String::new();
        for i in 0..200 {
            services.push_str(&format!(
                "  service-{i}: {{depends_on: [service-{}]}}\n",
                (i + 1) % 200
            ));
        }
        let r = review(&stack(&services), "", false);
        assert_eq!(codes(&r), ["dependency-cycle"]);
        assert!(r.issues[0].message.len() < 512);
        assert!(r.issues[0].message.contains("service-199 → service-0"));
    }
}
