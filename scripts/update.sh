#!/bin/bash
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BIN="${IPDETAIL_BIN:-}"
if [ -z "$BIN" ]; then
    for candidate in "$ROOT/backend/target/release/ipdetail" /usr/local/lib/ipdetail/ipdetail; do
        if [ -x "$candidate" ]; then
            BIN="$candidate"
            break
        fi
    done
fi
if [ -z "$BIN" ] || [ ! -x "$BIN" ]; then
    echo "找不到 ipdetail 二进制，请先构建或安装" >&2
    exit 1
fi

DATA_DIR="${IPDETAIL_DATA_DIR:-/usr/share/GeoIP}"
mkdir -p "$DATA_DIR"
cd "$DATA_DIR"
stage=$(mktemp -d .ipdetail.XXXXXX)
trap 'rm -rf "$stage"' EXIT
fetch() { curl -fsSL --max-time 120 --proto '=https' "$1"; }
month=$(date +%Y-%m)
fetch "https://download.db-ip.com/free/dbip-city-lite-$month.mmdb.gz" | gzip -dc > "$stage/dbip.mmdb"
fetch "https://download.db-ip.com/free/dbip-asn-lite-$month.mmdb.gz" | gzip -dc > "$stage/dbip-asn.mmdb"
fetch 'https://www.peeringdb.com/api/net?fields=asn,info_types' | jq -r '.data[] | select(.info_types | length > 0) | [.asn,(.info_types|join(","))] | @tsv' > "$stage/peering.tsv"
"$BIN" validate-data "$stage"
chmod 644 "$stage"/*
mv -f "$stage"/* .
