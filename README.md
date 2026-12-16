# ipdetail

离线 IPv4/IPv6 归属地、ASN 和网络机构分类查询，附带 `ipdetail` 命令、`fwlog` 防火墙日志工具和本地看板。查询在本地完成，不上传 IP；城市坐标和机构类型均为估算，机构类型不代表具体线路用途。

后端使用 Rust，前端使用 Vue 3 + Vite。

## 目录

```text
backend/     Rust 后端（查询、日志、SSE、HTTP 服务、中文地名词典）
frontend/    Vue 3 + Vite 前端（页面、组件、样式、地图底图）
scripts/     构建、安装、数据更新和 systemd 服务模板
```

## 构建与安装

Debian 13 需要 `rustc`、`cargo`、`nodejs`、`npm`，以及系统 crate：`librust-maxminddb-dev`、`librust-serde-dev`、`librust-serde-json-dev`、`librust-libc-dev`。

使用 Debian 系统 crate 时，在 `~/.cargo/config.toml` 配置：

```toml
[source.crates-io]
replace-with = "debian"

[source.debian]
directory = "/usr/share/cargo/registry"
```

```sh
scripts/build.sh      # 构建 Rust 后端和前端（首次会自动 npm ci）
scripts/install.sh    # 安装二进制、前端产物和命令链接
ipdetail 1.1.1.1 2400:3200::1
fwlog stat
```

安装位置：`/usr/local/lib/ipdetail/`，命令链接为 `/usr/local/bin/ipdetail`、`/usr/local/bin/fwlog`。

前端开发：`cd frontend && npm run dev`，开发服务器将 `/api` 代理到 `127.0.0.1:8765`。修改后执行 `npm run build` 并重新运行 `scripts/install.sh`。

## 数据来源与更新

数据目录默认 `/usr/share/GeoIP/`，可用 `IPDETAIL_DATA_DIR` 覆盖；前端目录可用 `IPDETAIL_FRONTEND` 覆盖。

| 数据源 | 本地文件 | 用途 | 获取方式 |
|---|---|---|---|
| [DB-IP City Lite](https://db-ip.com/db/download/ip-to-city-lite) | `dbip.mmdb` | 国家、省份、城市、经纬度（唯一归属地/坐标来源） | `scripts/update.sh` 自动下载当月 `dbip-city-lite-YYYY-MM.mmdb.gz` |
| [DB-IP ASN Lite](https://db-ip.com/db/download/ip-to-asn-lite) | `dbip-asn.mmdb` | ASN、机构名称、网络地址段 | `scripts/update.sh` 自动下载当月 `dbip-asn-lite-YYYY-MM.mmdb.gz` |
| [PeeringDB](https://www.peeringdb.com/) | `peering.tsv` | 网络机构业务分类 | `scripts/update.sh` 请求 `/api/net?fields=asn,info_types` 并用 `jq` 生成 |
| [MaxMind GeoLite2 City](https://dev.maxmind.com/geoip/geolite2-free-geolocation-data/) | `GeoLite2-City.mmdb`（可选） | 仅补充时区，不参与归属地和坐标判断 | 需 MaxMind 账号或 `geoipupdate` 手动获取 |
| GeoLite2 City Locations + [GeoNames cities1000](https://download.geonames.org/export/dump/) | `backend/data/place_zh.tsv` | 中文地名词典，构建时嵌入二进制 | 由 GeoLite2 中英文地名表和 GeoNames 中文别名生成，并使用 OpenCC `t2s` 简化；少量人工补充 |
| [Natural Earth](https://www.naturalearthdata.com/) | `frontend/public/land.geojson` | 世界地图陆地底图 | Natural Earth 110m Land（GeoJSON） |

`scripts/update.sh` 需要 `curl`、`gzip`、`jq` 和已构建/安装的 `ipdetail`。流程：下载当月数据到临时目录 → `ipdetail validate-data` 校验 → 全部通过后替换正式文件 → 失败保留旧文件。更新后执行：

```sh
systemctl restart ipdetail-dashboard
```

`GeoLite2-City.mmdb` 不在自动更新范围内，缺失时只显示时区 `-`。`place_zh.tsv` 可追加 `kind<TAB>country<TAB>english_lower<TAB>中文`（`kind`：`n` 国家、`s` 一级行政区、`c` 城市），重新构建安装生效；缺失译名回退英文原文。

旧版遗留的 `GeoLite2-ASN.mmdb`、`ip2region_v4/v6.xdb`、`GeoIP.dat`、`GeoIPv6.dat` 当前后端不再使用；删除前确认其他软件没有引用。

归属地和坐标来自同一条 DB-IP 记录，不混用不同数据库。城市坐标为估算位置，不同数据库可能存在差异。

## 命令行

```text
ipdetail 1.1.1.1 2400:3200::1   查询 IP 详情
fwlog 20                        最近 20 条日志
fwlog 20 allow                  仅放行
fwlog 20 drop                   仅拦截
fwlog today drop                今日拦截日志
fwlog top                       今日来源 IP 排名
fwlog stat                      nftables 累计计数
```

`fwlog` 需要本机 `NFT-ALLOW`、`NFT-NONCN4`、`NFT-IPV6`、`NFT-DEFAULT` 日志和读取权限。`fwlog` 及网页日志会忽略局域网 UDP 发现/广播噪声：67/68、137/138、546/547、1900、3702、5353、5355。

## 网页与 API

`ipdetail serve` 只监听 `127.0.0.1`，默认端口 `8765`。systemd 模板见 `scripts/ipdetail-dashboard.service`：

```ini
ExecStart=/usr/local/lib/ipdetail/ipdetail serve --port 8765 --host ip.liaoxy.top --site 114.17 22.32
```

- `/`：批量 IP 查询，结果列表和地图坐标点
- `/fwlog`：防火墙日志、全窗统计、来源排行、世界地图访问轨迹；支持 1 分钟/15 分钟/1 小时/24 小时和 100/500/2000 条显示上限
- 两页顶部显示 `/api/visitor` 返回的访客 IP
- 地图支持滚轮缩放、拖动平移和点击光点查看 IP 详情
- 批量接口 `POST /api/lookup`，每批最多 100 个 IPv4/IPv6；`/api/visitor` 返回访客 IP

```sh
curl -H 'Content-Type: application/json' \
  -d '{"ips":["112.95.164.178","31.14.32.5"]}' \
  http://127.0.0.1:8765/api/lookup
```

反向代理必须覆盖 `X-Real-IP`。仅日志相关路径需要 Basic Auth：`/fwlog`、`/api/events`、`/api/events/stream`，三者使用同一 realm；首页、静态资源、`/api/visitor`、`/api/lookup` 可开放访问。使用 CDN 时先配置可信代理真实 IP。

### SSE 与事件接口

```text
GET /api/events/stream?window=15m&limit=100
GET /api/events?window=15m&limit=100&cursor=<cursor>
```

`window=1m|15m|1h|24h`（默认 `15m`），`limit=100|500|2000`（默认 `100`），非法 `limit` 返回 `400`。

SSE 推送事件：

| event | 内容 |
|---|---|
| `snapshot` | 当前时间窗最近 `limit` 条流水、`stats`、`counts`、`cursor` |
| `update` | 新出现事件增量（最多 `limit` 条）及最新全窗 `stats` |
| `tick` | 每 10 秒发送 `cutoff`、`updated` 和最新 `stats` |

`events` 流水受 `limit` 限制；`stats` 和 `counts` 覆盖整个时间窗全部公网 IP 事件。REST 带 `cursor` 时仅返回新增事件；无效游标或异常积压返回 `reset: true` 快照。后端只在有 SSE 订阅时启动共享 `journalctl -k --follow`，最后一个订阅断开后自动结束。

Nginx SSE 配置需关闭缓冲并延长超时：

```nginx
location = /api/events/stream {
    proxy_pass http://127.0.0.1:8765;
    proxy_set_header Host $host;
    proxy_set_header X-Real-IP $remote_addr;
    proxy_set_header Authorization "";
    proxy_http_version 1.1;
    proxy_set_header Connection "";
    proxy_buffering off;
    proxy_cache off;
    gzip off;
    proxy_read_timeout 1h;
    proxy_send_timeout 1h;
}
```

## 运维说明

- 运行账号需要 `systemd-journal` 读取权限；建议启用安全隔离，服务模板已配置内存上限。
- journald 持久化目录 `/var/log/journal`，当前配置：总容量 100MB、保留 30 天、单文件 20MB、按 7 天轮转。
- 只有新增事件触发流动动画；光点在线条和光点按事件年龄衰减，最近 1 分钟逐渐变淡，60 秒后保持最低亮度。
- 未访问 `/fwlog` 时，后端不会常驻日志跟随进程。

## 许可与署名

- IP Geolocation by [DB-IP](https://db-ip.com)（CC BY 4.0）
- GeoLite2 City Locations：`This product includes GeoLite2 data created by MaxMind, available from https://www.maxmind.com`（CC BY-SA 4.0）
- 中文城市别名补充自 [GeoNames](https://www.geonames.org/)（CC BY 4.0）
- 地图底图来自 [Natural Earth](https://www.naturalearthdata.com/)（Public Domain）
- 网络分类数据来自 [PeeringDB](https://www.peeringdb.com/)，按 PeeringDB Terms 使用
