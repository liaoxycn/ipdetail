#!/bin/sh
set -eu
ROOT=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
BIN="$ROOT/backend/target/release/ipdetail"
DIST="$ROOT/frontend/dist"
if [ ! -x "$BIN" ]; then
    echo "缺少发布版二进制：$BIN，请先执行 scripts/build.sh" >&2
    exit 1
fi
if [ ! -f "$DIST/index.html" ]; then
    echo "缺少前端构建产物：$DIST/index.html，请先执行 scripts/build.sh" >&2
    exit 1
fi

LIB=/usr/local/lib/ipdetail
install -d -m 755 /usr/local/bin
install -d -m 755 "$LIB"
chmod 755 "$LIB"

install -m 755 "$BIN" "$LIB/ipdetail.new"
mv -Tf "$LIB/ipdetail.new" "$LIB/ipdetail"

rm -rf "$LIB/frontend.new" "$LIB/frontend.old"
install -d -m 755 "$LIB/frontend.new"
cp -a "$DIST/." "$LIB/frontend.new/"
chmod -R a+rX "$LIB/frontend.new"
if [ -d "$LIB/frontend" ]; then
    mv "$LIB/frontend" "$LIB/frontend.old"
fi
mv "$LIB/frontend.new" "$LIB/frontend"
rm -rf "$LIB/frontend.old" "$LIB/web" "$LIB/__pycache__"
rm -f "$LIB/ipdetail.py" "$LIB/dashboard.py"

for name in ipdetail fwlog; do
    rm -f "/usr/local/bin/$name.new"
    ln -s "$LIB/ipdetail" "/usr/local/bin/$name.new"
    mv -Tf "/usr/local/bin/$name.new" "/usr/local/bin/$name"
done
