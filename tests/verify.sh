#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cli="${OPENIDEA_SOURCE:?Set OPENIDEA_SOURCE to a disposable OpenIDEA checkout}/target/debug/openidea-plugin"
test -x "$cli"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' plugin.toml)
test "$version" = "$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml)"
mkdir -p dist/unsigned
export COMPOSE_HELPER_ARCHIVE="$PWD/dist/unsigned/norosaroyan.docker-compose-helper-$version.oiplugin"
set -x
cargo fmt --all --check
rustfmt --edition 2024 --check tests/sdk/compose.rs
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
RUSTFLAGS="--remap-path-prefix=$HOME=/home/builder" cargo build --locked --target wasm32-wasip2 --release
cp target/wasm32-wasip2/release/openidea_docker_compose_helper.wasm dist/plugin.wasm
"$cli" pack . --out "$COMPOSE_HELPER_ARCHIVE"
"$cli" check "$COMPOSE_HELPER_ARCHIVE"
sh tests/host.sh
if [ "${COMPOSE_HELPER_UI:-0}" = 1 ]; then
    sh tests/menu.sh
    node tests/ui/verify.cjs
fi
cd dist/unsigned
shasum -a 256 "${COMPOSE_HELPER_ARCHIVE##*/}" > "${COMPOSE_HELPER_ARCHIVE##*/}.sha256"
shasum -a 256 -c "${COMPOSE_HELPER_ARCHIVE##*/}.sha256"
