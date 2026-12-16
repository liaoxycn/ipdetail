#!/bin/sh
set -eu
ROOT=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)

cd "$ROOT/backend"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-1}"
cargo build --release "$@"

cd "$ROOT/frontend"
if [ ! -d node_modules ]; then
    npm ci --no-audit --no-fund
fi
npm run build
