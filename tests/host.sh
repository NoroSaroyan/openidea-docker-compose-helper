#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
export COMPOSE_HELPER_ROOT="$PWD"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' plugin.toml)
export COMPOSE_HELPER_ARCHIVE="${COMPOSE_HELPER_ARCHIVE:-$PWD/dist/unsigned/norosaroyan.docker-compose-helper-$version.oiplugin}"
test -r "$COMPOSE_HELPER_ARCHIVE"
cd "${OPENIDEA_SOURCE:?Set OPENIDEA_SOURCE to a disposable OpenIDEA checkout}"
case $(git rev-parse HEAD) in
    # 0.1.62's internal completion command has no channel for early results.
    71464ce92e6713074ac162894e904a314adae50c) adapt='/Early results in 0.1.63/d' ;;
    7e204e15aed6c2305d36e565c8133a2b03639484) adapt='' ;;
    *) echo "Use a clean checkout of v0.1.62 or v0.1.63." >&2; exit 1 ;;
esac
git diff --quiet HEAD
target=crates/ide-host/tests/compose_helper_local.rs
set -C
sed "$adapt" "$COMPOSE_HELPER_ROOT/tests/sdk/compose.rs" > "$target"
trap 'rm -f "$target"' EXIT
if [ "${OPENIDEA_GALLERY:-0}" = 1 ]; then
    cat "$COMPOSE_HELPER_ROOT/tests/sdk/gallery.rs" >> "$target"
fi
export CARGO_PROFILE_DEV_DEBUG=0
export CARGO_PROFILE_TEST_DEBUG=0
RUSTUP_TOOLCHAIN="${OPENIDEA_RUST_TOOLCHAIN:-1.98.0}" cargo test --locked -p ide-host --test compose_helper_local --quiet -- --nocapture
