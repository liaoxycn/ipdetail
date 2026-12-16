#!/bin/sh
set -eu
cd "$(dirname "$0")"
install -d /usr/local/lib/ipdetail/web /usr/local/bin
install -m 755 ipdetail.py dashboard.py /usr/local/lib/ipdetail/
install -m 644 web/* /usr/local/lib/ipdetail/web/
ln -sfn /usr/local/lib/ipdetail/ipdetail.py /usr/local/bin/ipdetail
install -m 755 fwlog /usr/local/bin/fwlog.new
mv -Tf /usr/local/bin/fwlog.new /usr/local/bin/fwlog
