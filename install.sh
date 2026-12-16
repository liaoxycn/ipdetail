#!/bin/sh
set -eu
cd "$(dirname "$0")"
install -d /usr/local/lib/ipdetail /usr/local/bin
install -m 755 ipdetail.py /usr/local/lib/ipdetail/ipdetail.py
ln -sfn /usr/local/lib/ipdetail/ipdetail.py /usr/local/bin/ipdetail
install -m 755 fwlog /usr/local/bin/fwlog.new
mv -Tf /usr/local/bin/fwlog.new /usr/local/bin/fwlog
