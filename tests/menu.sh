#!/bin/sh
set -eu
export COMPOSE_HELPER_ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "${OPENIDEA_SOURCE:?Set OPENIDEA_SOURCE to a disposable OpenIDEA checkout}"
target=src/features/plugins/__tests__/composeHelperLocal.test.tsx
completion=src/features/plugins/__tests__/composeCompletionLocal.test.ts
set -C
cat "$COMPOSE_HELPER_ROOT/tests/sdk/sidebar.test.tsx" > "$target"
trap 'rm -f "$target"' EXIT
cat "$COMPOSE_HELPER_ROOT/tests/sdk/completion.test.ts" > "$completion"
trap 'rm -f "$target" "$completion"' EXIT
if [ "${OPENIDEA_TYPECHECK:-0}" = 1 ]; then
    node_modules/.bin/tsrs --noEmit
fi
node_modules/.bin/vitest run "$target" "$completion"
