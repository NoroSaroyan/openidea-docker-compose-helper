# Docker Compose Helper for OpenIDEA

Find out which services need to start first, why a host port is in use twice and where a misspelled dependency should point. Check the YAML as you edit, even on a machine without Docker.

![OpenIDEA previews a one-line host port change from 8080 to 8081. The Issues tab links to both services.](docs/screenshots/quick-fix.png)

## Try it in a minute

1. In **Settings → Plugins → Available**, search for **Docker Compose Helper**. To install directly, download the signed package and checksum for [OpenIDEA 0.1.63](https://github.com/NoroSaroyan/openidea-docker-compose-helper/releases/tag/v0.1.1) or [0.1.62](https://github.com/NoroSaroyan/openidea-docker-compose-helper/releases/tag/v0.1.0), verify the SHA-256 and choose **Settings → Plugins → ⚙ → Install Plugin from Package File…**.
2. Open a copy of [the shop example](examples/shop/compose.yaml) in a trusted project. It has two intentional errors. You don’t need to start the services.
3. Choose **Tools → Docker Compose Helper**. In **Issues**, click **api:13**. In the editor, choose **Show Context Actions** (Alt+Enter or ⌥↵ in the IntelliJ keymap). Preview **Change api host port from 8080 to 8081**. The container still listens on `3000`.
4. Apply the edit. Click **Refresh** in the sidebar, then **worker:28**. Use the same action to change `apix` to `api`. Refresh again: the two warnings clear and `worker` moves into the dependency order.

## Explore a stack

Open the right tool window, use Find Action, or right-click a standard Compose file in the project tree, editor or editor tab. Choose a file and a profile at the top. **Default** includes services with no profile. A named profile adds those services to the default set. **All profiles** also reveals services whose profile comes from a variable.

| Tab | What to look for |
| --- | --- |
| **Services** | Expand a service to see its dependencies, wait conditions, dependents, named resources and ports. Click a line number to open its definition or a warning to isolate its issues. The groups show dependency order, independent of how fast containers start. |
| **Ports** | Search by service, address, protocol or a port inside a range. See automatic allocations, fixed mappings and both sides of a collision. |
| **Issues** | Follow source links for broken references, cycles, disabled health checks, invalid dependency options, duplicate container names, port conflicts and incompatible network settings. |

![The API service expanded beside its Compose definition, showing wait conditions, dependents and published port.](docs/screenshots/editor-services.png)

While the sidebar has focus, press `/` or Ctrl/Cmd+F to search. Press ↓ to move into results. On a service, use → and ← to expand and collapse, or Shift+Enter to jump to its definition. On a tab, use ← and → to switch tabs. Escape clears a search.

## In the editor

- Hover over a service, named resource or port to inspect references and mappings. Use **Go to Definition** on a reference. Matching references and conflicting port mappings highlight together.
- Complete service, network, volume, config and secret names, plus `depends_on` conditions and `required` values. The plugin supplements OpenIDEA’s built-in Compose suggestions.
- Use **Show Context Actions** for a single, clear spelling correction or a different literal host port. Suggestions skip known host ports and ranges in every profile, including allocation pools. The editor previews the proposed change; you decide whether to apply it.
- If `store:/data` has no matching volume, try **Declare volume store**. The action inserts `store: {}` under `volumes`, adding the section if necessary. It also works for ordinary named networks. Check the preview: an external resource or custom driver needs its own configuration. The plugin never creates Docker resources.
- Diagnostics follow unsaved edits for the default profile. Refresh the sidebar to read the latest editor text. It asks for a refresh if a change could make a source link stale.

## Scope and permissions

**`project.read`** is the only requested permission. The plugin finds Compose files, reads the selected document and opens source locations. Editor providers receive the current YAML from OpenIDEA. The sandboxed sidebar receives service and resource names, port mappings and issue locations. It receives no raw YAML, environment assignments or secret contents. No Docker commands, network connections, shell access, telemetry or background file watchers.

- Recognizes `compose.yaml`, `compose.yml`, `docker-compose.yaml`, `docker-compose.yml` and named variants such as `compose.override.yaml` or `docker-compose-dev.yml`. Standard filenames also get context menu actions.
- Analyzes one document at a time, including ordinary YAML aliases and merges. It skips variable-derived values. Named variants, `include`, `jobs` and `extends` can rely on another file, so missing-reference checks and quick fixes are limited to complete, standalone configurations.
- The sidebar shows what the YAML declares. It cannot determine which ports are free on your machine, inspect container health or predict runtime readiness. For a merged stack, validate the final configuration with your usual Compose workflow.
- Limits: 192 KiB per document, 256 services, 512 port mappings, 2,048 references, 128 named profiles, 100 reported issues and 256 file search matches. The sidebar explains unsupported or oversized input.

## Build and verification

The SDK is pinned to [OpenIDEA v0.1.62](https://github.com/l0ng-ai/openidea/tree/v0.1.62). Use a **disposable** checkout of that tag or [v0.1.63](https://github.com/l0ng-ai/openidea/tree/v0.1.63). Run from this repository with Git, Rustup, Node 24, pnpm 11.21.0 and Chrome:

```sh
export OPENIDEA_SOURCE=/absolute/path/to/openidea-v0.1.62
rustup toolchain install 1.95.0 --profile minimal --component clippy,rustfmt --target wasm32-wasip2
rustup toolchain install 1.98.0 --profile minimal
CARGO_PROFILE_DEV_DEBUG=0 cargo +1.98.0 build --locked --manifest-path "$OPENIDEA_SOURCE/Cargo.toml" -p ide-host --bin openidea-plugin
pnpm --dir "$OPENIDEA_SOURCE" install --frozen-lockfile
npm ci --ignore-scripts --prefix tests/ui
RUSTUP_TOOLCHAIN=1.95.0 OPENIDEA_TYPECHECK=1 COMPOSE_HELPER_UI=1 sh tests/verify.sh
```

`cargo test --locked` runs the offline Rust tests once dependencies are cached. Full verification adds formatting, Clippy, locked release packaging, validation and host tests. It checks editor previews, applied edits, completion, menus and the archived sidebar with OpenIDEA’s bridge, Chrome and axe. The scripts temporarily add tests to the host checkout and remove them on exit.

`dist/unsigned/` contains the API 1.25 package and SHA-256. To test that exact file on the other host, switch `OPENIDEA_SOURCE` to its prepared checkout and run these in sequence:

```sh
export COMPOSE_HELPER_ARCHIVE="$PWD/dist/unsigned/norosaroyan.docker-compose-helper-0.1.1.oiplugin"
sh tests/host.sh
OPENIDEA_TYPECHECK=1 sh tests/menu.sh
node tests/ui/verify.cjs
```

**Release builds:** Tag `v0.1.0` uses the output of `tests/verify.sh` (API 1.25). For `v0.1.1`, use the v0.1.63 host and run `sh tests/gallery.sh` after verification. It sets the API requirement to 1.26 and adds the localized screenshots from `docs/gallery.toml`. The archive to sign is in `dist/gallery/`. Both public releases run the same checks. Local builds are unsigned.

Two optional reference tests use the Docker Compose CLI on synthetic input and read the [pinned `docker/awesome-compose` examples](https://github.com/docker/awesome-compose/tree/2fee7d3e736cd8a6576bdbc8ac8b85508b5f5959). Neither starts containers.

```sh
COMPOSE_SAMPLES=/absolute/path/to/awesome-compose cargo test --locked reference:: -- --ignored --nocapture
```

[Compose specification](https://docs.docker.com/reference/compose-file/) · [License](LICENSE) · [Third-party notices](NOTICE)
