#!/usr/bin/python3
"""Loopback HTTP dashboard for ipdetail and nftables journal events."""
import argparse
from collections import Counter
from functools import lru_cache
from http.server import BaseHTTPRequestHandler, HTTPServer
import ipaddress
import json
import logging
from pathlib import Path
import re
import subprocess
import time
from urllib.parse import parse_qs, urlsplit

from ipdetail import db, lookup, name

WEB = Path(__file__).resolve().parent / 'web'
ASSETS = {
    '/': ('index.html', 'text/html; charset=utf-8'),
    '/fwlog': ('fwlog.html', 'text/html; charset=utf-8'),
    '/app.js': ('app.js', 'text/javascript; charset=utf-8'),
    '/style.css': ('style.css', 'text/css; charset=utf-8'),
    '/land.geojson': ('land.geojson', 'application/geo+json'),
}
TAGS = ('ALLOW', 'NONCN4', 'IPV6', 'DEFAULT')
EVENT = re.compile(r'^NFT-(' + '|'.join(TAGS) + r')\s+(.*)$')
DETAIL_FIELDS = ('region', 'kind', 'asn', 'organization', 'network', 'timezone',
                 'accuracy_km', 'isp', 'source', 'category')
BATCH_LIMIT = 100
LOG_LIMIT = 500


@lru_cache(maxsize=512)
def coordinates(ip):
    for kind in ('City', 'dbip'):
        record = db(kind).get(str(ip)) or {}
        location = record.get('location', {})
        if 'latitude' in location and 'longitude' in location:
            return [location['longitude'], location['latitude']]
    return None


def detail(ip):
    result = dict(zip(DETAIL_FIELDS, lookup(ip)))
    result['ip'] = str(ip)
    if ip.is_global and not ip.is_multicast:
        record = db('dbip').get(str(ip)) or {}
        parts = [record.get('country', {}), *record.get('subdivisions', []), record.get('city', {})]
        result['dbip'] = '/'.join(dict.fromkeys(filter(None, map(name, parts))))
        result['point'] = coordinates(ip)
    return result


def read_events(window, limit):
    result = subprocess.run(
        ['/usr/bin/journalctl', '-k', '--no-pager', '-o', 'json',
         '--since=-' + window, '-n', str(limit),
         '-g', '^NFT-(' + '|'.join(TAGS) + ') '],
        capture_output=True, timeout=5, check=False,
    )
    if result.returncode and (result.stderr or result.returncode != 1):
        raise RuntimeError(result.stderr.decode(errors='replace').strip() or 'journalctl failed')
    events = []
    for line in result.stdout.splitlines():
        entry = json.loads(line)
        message = entry.get('MESSAGE', '')
        match = EVENT.match(message) if isinstance(message, str) else None
        if not match:
            continue
        tag, body = match.groups()
        fields = dict(item.split('=', 1) for item in body.split() if '=' in item)
        try:
            ip = ipaddress.ip_address(fields.get('SRC', ''))
        except ValueError:
            continue
        if not ip.is_global or ip.is_multicast:
            continue
        region, kind, asn, org, _, _, _, isp, *_ = lookup(ip)
        events.append({'id': entry['__CURSOR'], 'time': int(entry['__REALTIME_TIMESTAMP']) // 1000,
                       'tag': tag, 'ip': str(ip), 'region': region, 'kind': kind,
                       'asn': asn, 'organization': org, 'isp': isp,
                       'protocol': fields.get('PROTO', ''), 'port': fields.get('DPT', ''),
                       'point': coordinates(ip)})
    return events


class Dashboard(HTTPServer):
    def __init__(self, port, site, host):
        super().__init__(('127.0.0.1', port), Handler)
        self.site = site
        self.hosts = {'127.0.0.1', 'localhost'} | ({host} if host else set())
        self.snapshots = {}

    def get_request(self):
        socket, address = super().get_request()
        socket.settimeout(3)
        return socket, address

    def snapshot(self, window):
        fetched, payload = self.snapshots.get(window, (0, None))
        if payload is None or time.monotonic() - fetched >= 4:
            events = read_events(window, LOG_LIMIT)
            payload = {'events': events, 'counts': Counter(event['tag'] for event in events),
                       'site': self.site, 'limit': LOG_LIMIT, 'updated': time.time() * 1000}
            self.snapshots[window] = (time.monotonic(), payload)
        return payload


class Handler(BaseHTTPRequestHandler):
    def visitor(self):
        # Only the loopback proxy is trusted to overwrite X-Real-IP.
        value = self.headers.get('X-Real-IP', self.client_address[0])
        try:
            return str(ipaddress.ip_address(value))
        except ValueError:
            return ''

    def allowed_host(self):
        host = self.headers.get('Host', '').split(':', 1)[0].lower()
        return host in self.server.hosts

    def reply(self, status, data, media):
        self.send_response(status)
        self.send_header('Content-Type', media)
        self.send_header('Content-Length', str(len(data)))
        self.send_header('Cache-Control', 'no-store')
        self.send_header('X-Content-Type-Options', 'nosniff')
        self.send_header('Content-Security-Policy', "default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'self'")
        self.end_headers()
        self.wfile.write(data)

    def json(self, status, payload):
        self.reply(status, json.dumps(payload, ensure_ascii=False).encode(), 'application/json')

    def do_GET(self):
        if not self.allowed_host():
            return self.json(403, {'error': '未授权的看板域名'})
        url = urlsplit(self.path)
        if url.path in ASSETS:
            asset, media = ASSETS[url.path]
            return self.reply(200, (WEB / asset).read_bytes(), media)
        if url.path == '/api/visitor':
            return self.json(200, {'ip': self.visitor()})
        if url.path != '/api/events':
            return self.json(404, {'error': '页面不存在'})
        window = parse_qs(url.query).get('window', ['15m'])[0]
        if window not in ('1m', '15m', '1h', '24h'):
            return self.json(400, {'error': '无效的时间范围'})
        try:
            payload = self.server.snapshot(window)
        except (OSError, RuntimeError, ValueError, subprocess.TimeoutExpired):
            logging.exception('Reading firewall events')
            return self.json(503, {'error': '暂时无法读取防火墙日志或归属地数据库'})
        self.json(200, payload)

    def do_POST(self):
        host = self.headers.get('Host', '')
        if not self.allowed_host() or self.headers.get('Origin') not in (None, f'http://{host}', f'https://{host}'):
            return self.json(403, {'error': '请求来源无效'})
        if self.path != '/api/lookup':
            return self.json(404, {'error': '页面不存在'})
        if self.headers.get_content_type() != 'application/json':
            return self.json(415, {'error': '需要 JSON 请求'})
        length = self.headers.get('Content-Length', '')
        if not length.isascii() or not length.isdecimal() or len(length) > 5 or int(length) > 8192:
            return self.json(413, {'error': '请求过大'})
        try:
            payload = json.loads(self.rfile.read(int(length)))
        except (ValueError, TimeoutError):
            return self.json(400, {'error': '无效的 JSON 请求'})
        values = payload.get('ips') if isinstance(payload, dict) else None
        if not isinstance(values, list) or not 1 <= len(values) <= BATCH_LIMIT:
            return self.json(400, {'error': f'每批请输入 1 至 {BATCH_LIMIT} 个 IP'})
        results = []
        try:
            for value in values:
                try:
                    if not isinstance(value, str) or '%' in value:
                        raise ValueError
                    ip = ipaddress.ip_address(value.strip())
                except ValueError:
                    results.append({'ip': str(value), 'error': '无效的 IPv4 或 IPv6 地址'})
                    continue
                results.append(detail(ip))
        except (OSError, ValueError):
            logging.exception('Reading IP databases')
            return self.json(503, {'error': '暂时无法读取归属地数据库'})
        self.json(200, {'results': results})

    def log_request(self, code='-', size='-'):
        if str(code).startswith('5'):
            self.log_message('HTTP %s', code)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--port', type=int, default=8765)
    parser.add_argument('--site', type=float, nargs=2, metavar=('LONGITUDE', 'LATITUDE'))
    parser.add_argument('--host', help='Hostname of an authenticated reverse proxy')
    args = parser.parse_args()
    if args.site and not (-180 <= args.site[0] <= 180 and -90 <= args.site[1] <= 90):
        parser.error('site coordinates out of range')
    with Dashboard(args.port, args.site, args.host) as server:
        server.serve_forever()


if __name__ == '__main__':
    main()
