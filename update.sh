#!/bin/bash
set -euo pipefail
cd /usr/share/GeoIP
stage=$(mktemp -d .ipdetail.XXXXXX)
trap 'rm -rf "$stage"' EXIT
fetch() { curl -fsSL --max-time 120 --proto '=https' "$1"; }
month=$(date +%Y-%m)
fetch "https://download.db-ip.com/free/dbip-city-lite-$month.mmdb.gz" | gzip -dc > "$stage/dbip.mmdb"
fetch 'https://www.peeringdb.com/api/net?fields=asn,info_types' | jq -r '.data[] | select(.info_types | length > 0) | [.asn,(.info_types|join(","))] | @tsv' > "$stage/peering.tsv"
for v in 4 6; do
    fetch "https://raw.githubusercontent.com/lionsoul2014/ip2region/master/data/ip2region_v$v.xdb" > "$stage/ip2region_v$v.xdb"
done
/usr/bin/python3 -I - "$stage" <<'PY'
import maxminddb, sys, pathlib
p = pathlib.Path(sys.argv[1])
with maxminddb.open_database(str(p/'dbip.mmdb')) as db:
    if not db.get('1.1.1.1'): raise ValueError('Invalid DB-IP file')
with (p/'peering.tsv').open() as f:
    if sum(1 for line in f if line.split('\t')[0].isdigit()) < 10000: raise ValueError('Incomplete PeeringDB')
for v in (4,6):
    path = p/f'ip2region_v{v}.xdb'
    with path.open('rb') as f:
        header = f.read(20)
    if header[16] != v or int.from_bytes(header[12:16],'little') + (14 if v==4 else 38) != path.stat().st_size:
        raise ValueError('Invalid ip2region file')
PY
chmod 644 "$stage"/*
mv -f "$stage"/* .
