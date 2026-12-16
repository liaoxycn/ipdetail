# ipdetail

离线 IPv4/IPv6 城市、运营商、ASN 和机构分类查询。查询不上传 IP。机构类型不等于用户线路类型；城市为估算位置。

Rust 后端同时提供 `ipdetail` 查询、`fwlog` 日志查看和本地看板 HTTP 服务。网页前端使用 Vue 3 + Vite 重写，位于 `frontend/`。

## 目录

```text
backend/     Rust Cargo 项目（查询、日志跟随/SSE、HTTP 服务）
  data/      离线中文地名词典 place_zh.tsv
frontend/    Vue 3 + Vite 前端
  src/       页面、组件、API 与样式
  public/    世界地图底图
  dist/      构建产物（安装时复制到运行目录）
scripts/     构建、安装、数据更新和 systemd 服务模板
```

## 构建与安装

Debian 13 需要 `rustc cargo`、`nodejs`、`npm`，以及 `librust-maxminddb-dev librust-serde-dev librust-serde-json-dev librust-libc-dev`。使用系统打包的 Rust crate 时，可在 `~/.cargo/config.toml` 配置：

```toml
[source.crates-io]
replace-with = "debian"

[source.debian]
directory = "/usr/share/cargo/registry"
```

然后：

```sh
scripts/build.sh
scripts/install.sh
ipdetail 1.1.1.1 2400:3200::1
fwlog stat
```

`scripts/build.sh` 会构建 Rust 发布版并执行前端 `npm run build`（首次缺少 `frontend/node_modules` 时自动 `npm ci`）。`scripts/install.sh` 会安装 `/usr/local/lib/ipdetail/ipdetail`、将 `frontend/dist/` 复制到 `/usr/local/lib/ipdetail/frontend/`，并建立 `/usr/local/bin/ipdetail` 和 `/usr/local/bin/fwlog` 符号链接。

前端开发时可执行 `cd frontend && npm run dev`；开发服务器会把 `/api` 代理到 `127.0.0.1:8765`，修改样式与组件后重新执行 `npm run build` 即可生成部署产物。部署后的静态资源与页面均由 Rust 后端从 `frontend/` 目录提供。

## 数据来源与获取方式

数据目录默认为 `/usr/share/GeoIP/`，可用环境变量 `IPDETAIL_DATA_DIR` 覆盖；前端目录可用 `IPDETAIL_FRONTEND` 覆盖。

归属地、坐标和 ASN 统一以 **当月 DB-IP Lite** 为权威来源，网络机构分类来自 PeeringDB。`ipdetail` 在本地完成全部查询，不调用第三方在线查询接口。

| 数据源 | 本地文件 | 用途 | 获取方式 | 许可 / 署名 |
|---|---|---|---|---|
| [DB-IP City Lite](https://db-ip.com/db/download/ip-to-city-lite) | `dbip.mmdb` | 国家、一级行政区、城市、经纬度（唯一归属地/坐标来源） | 当月免费文件：`https://download.db-ip.com/free/dbip-city-lite-YYYY-MM.mmdb.gz`；`scripts/update.sh` 自动下载 | CC BY 4.0；署名为 `IP Geolocation by DB-IP (https://db-ip.com)` |
| [DB-IP ASN Lite](https://db-ip.com/db/download/ip-to-asn-lite) | `dbip-asn.mmdb` | ASN、机构名称、网络地址段、运营商简称推导 | 当月免费文件：`https://download.db-ip.com/free/dbip-asn-lite-YYYY-MM.mmdb.gz`；`scripts/update.sh` 自动下载 | CC BY 4.0；同上署名 |
| [PeeringDB](https://www.peeringdb.com/) | `peering.tsv` | ASN 所属机构的业务类型分类（不表示具体 IP 的线路用途） | `https://www.peeringdb.com/api/net?fields=asn,info_types`；`scripts/update.sh` 用 `curl` 下载、`jq` 转为 `asn<TAB>category1,category2` | 按 [PeeringDB Terms](https://www.peeringdb.com/terms) 使用 |
| [MaxMind GeoLite2 City](https://dev.maxmind.com/geoip/geolite2-free-geolocation-data/) | `GeoLite2-City.mmdb`（可选） | 仅补充时区字段；不参与归属地和坐标判断 | 需要 MaxMind 账号和 License Key，可用 [geoipupdate](https://github.com/maxmind/geoipupdate) 下载并更新；不属于 `scripts/update.sh` 自动更新范围 | GeoLite2 EULA / CC BY-SA 4.0；署名 `This product includes GeoLite2 data created by MaxMind, available from https://www.maxmind.com` |
| MaxMind GeoLite2 City Locations（中文地名词典的源数据） | `backend/data/place_zh.tsv`（构建时嵌入二进制） | 将 DB-IP 英文地名翻译为中文 | 从 GeoLite2 City Locations 的 `GeoLite2-City-Locations-en.csv` 与 `GeoLite2-City-Locations-zh-CN.csv` 提取地名映射；当前词典快照基于 2024-10-19 版本，再结合 GeoNames 与人工补充 | GeoLite2 EULA / CC BY-SA 4.0；保留 MaxMind 署名 |
| [GeoNames cities1000](https://download.geonames.org/export/dump/) | 用于生成 `backend/data/place_zh.tsv` | 补充海外城市中文别名 | `https://download.geonames.org/export/dump/cities1000.zip`；读取每行中文别名并用 [OpenCC](https://github.com/BYVoid/OpenCC) `t2s` 转为简体；不随运行时下载 | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/)；署名 `geonames.org` |
| [Natural Earth](https://www.naturalearthdata.com/) | `frontend/public/land.geojson` | 网页世界地图陆地底图 | [Natural Earth 110m Land](https://www.naturalearthdata.com/downloads/110m-physical-vectors/110m-land/)，GeoJSON FeatureCollection；可替换为其他同格式底图 | Public Domain，见 [Terms of Use](https://www.naturalearthdata.com/about/terms-of-use/) |

### 自动更新脚本

```sh
scripts/update.sh
```

脚本要求已安装 `curl`、`gzip`、`jq`，并已构建或安装 `ipdetail` 二进制（可用 `IPDETAIL_BIN` 指定路径）。

流程：

1. 根据当前年月下载 `dbip-city-lite-YYYY-MM.mmdb.gz`、`dbip-asn-lite-YYYY-MM.mmdb.gz`。
2. 下载 PeeringDB `/api/net?fields=asn,info_types`，过滤并生成 `peering.tsv`。
3. 下载到数据目录下的临时目录，执行 `ipdetail validate-data <临时目录>` 校验 MMDB 和 `peering.tsv`。
4. 校验通过后替换数据目录中的 `dbip.mmdb`、`dbip-asn.mmdb`、`peering.tsv`；下载或校验失败时保留旧文件。
5. 数据目录遵循 `IPDETAIL_DATA_DIR`，默认 `/usr/share/GeoIP`。

需要重启或重新加载 `ipdetail-dashboard` 以让服务打开新的数据库文件：

```sh
systemctl restart ipdetail-dashboard
```

`GeoLite2-City.mmdb` 和 `backend/data/place_zh.tsv` 不在 `scripts/update.sh` 自动更新范围内：

- `GeoLite2-City.mmdb` 需要 MaxMind 账号自行下载，或使用 `geoipupdate` 定期更新；缺失时只显示时区 `-`。
- `place_zh.tsv` 是构建时嵌入的离线词典。新增未收录小地名时，可在文件中追加 `kind<TAB>country<TAB>english_lower<TAB>中文` 行（`kind` 为 `n` 国家、`s` 一级行政区、`c` 城市，`country` 为 ISO 代码或 `*`），然后重新执行 `scripts/build.sh && scripts/install.sh`。未收录的名称会回退显示英文原文。

### 文件说明与旧版遗留文件

当前 Rust 后端实际读取：

```text
dbip.mmdb            必选，DB-IP City Lite
dbip-asn.mmdb        必选，DB-IP ASN Lite
peering.tsv          必选，PeeringDB 分类
GeoLite2-City.mmdb   可选，仅用于时区
```

以下文件可能存在于旧服务器数据目录，但**当前 Rust 后端和 `scripts/update.sh` 不使用**：

| 文件 | 旧来源 | 状态 |
|---|---|---|
| `GeoLite2-ASN.mmdb` | MaxMind GeoLite2 ASN | 已被 `dbip-asn.mmdb` 取代 |
| `ip2region_v4.xdb`、`ip2region_v6.xdb` | [ip2region](https://github.com/lionsoul2014/ip2region) | 不再参与查询 |
| `GeoIP.dat`、`GeoIPv6.dat` | MaxMind 旧版 GeoIP | 不再参与查询 |

是否删除这些文件请先确认服务器上其他软件没有使用。

### 中文地名说明

DB-IP 部分海外小城市只有英文名称。`backend/data/place_zh.tsv` 内置了常见中译名，来源为 MaxMind GeoLite2 City Locations 中英文表、GeoNames 中文别名（经 OpenCC 简体化）及少量人工译名；查询时优先使用中文译名，缺失时回退原文。中国运营商简称由 DB-IP ASN 机构名称推导。

### 归属地与坐标说明

归属地（国家/省份/城市）和经纬度来自同一条 DB-IP 记录，不会把不同数据库的城市名和坐标拼接。城市位置为 IP 数据库的估算坐标，不代表设备实际位置；不同数据库之间仍可能存在差异。地图底图坐标使用 WGS84 经纬度。

## 命令行

```text
ipdetail 1.1.1.1 2400:3200::1
fwlog 20                 # 最近 20 条日志
fwlog 20 allow           # 仅放行
fwlog 20 drop            # 仅拦截
fwlog today drop
fwlog top                # 今日抽样来源 IP 排名
fwlog stat               # nftables 计数器
```

`fwlog` 需要本机已有的 `NFT-ALLOW`、`NFT-NONCN4`、`NFT-IPV6`、`NFT-DEFAULT` 日志及相应读取权限。

批量 IP 查询可直接使用 HTTP API：

```sh
curl -H 'Content-Type: application/json' \
  -d '{"ips":["112.95.164.178","31.14.32.5"]}' \
  http://127.0.0.1:8765/api/lookup
```

每批最多 100 个 IPv4/IPv6 地址。

## 网页看板

`ipdetail serve` 只监听 `127.0.0.1`，默认端口 `8765`。系统服务模板见 `scripts/ipdetail-dashboard.service`：

```ini
ExecStart=/usr/local/lib/ipdetail/ipdetail serve --port 8765 --host ip.liaoxy.top --site 114.17 22.32
```

- `/`：批量 IP 查询（每批最多 100 个 IPv4/IPv6），结果以列表面板展示，并在地图中标记估算坐标
- `/fwlog`：防火墙日志、来源排行与世界地图访问轨迹，支持最近 1 分钟、15 分钟、1 小时及 24 小时筛选；通过 SSE 服务端推送实时增量日志；点击地图光点可查看来源 IP 详情，地图支持滚轮缩放和拖动平移
- 两页顶部显示服务器看到的访客 IP
- `/api/lookup` 为批量查询接口；`/api/visitor` 返回访客 IP

运行账号需要 systemd journal 读取权限。反向代理必须覆盖 `X-Real-IP`（Nginx：`proxy_set_header X-Real-IP $remote_addr;`）。`/fwlog`、`/api/events` 和 `/api/events/stream` 必须启用同一 realm 的 HTTPS Basic Auth，确保页面加载后 EventSource 复用认证凭据；首页、静态资源、`/api/visitor` 和 `/api/lookup` 可以开放访问。不要公开未经认证的日志接口。使用 CDN 时需先配置可信代理真实 IP。

### SSE 实时增量日志

`GET /api/events/stream?window=15m&limit=100` 是 SSE（`text/event-stream`）接口，支持 `window=1m|15m|1h|24h`（默认 `15m`）和 `limit=100|500|2000`（默认 `100`）。

后端只在存在 SSE 订阅连接时启动共享的 `journalctl -k --follow --no-pager -o json -g '^NFT-(ALLOW|NONCN4|IPV6|DEFAULT) ' --lines=0` 跟随进程，解析新出现的内核 nftables 日志并广播给所有 SSE 订阅者；最后一个订阅断开后自动结束跟随进程。不需要前端定时轮询，也不会为每个客户端重复运行日志扫描。

连接建立后的推送格式：

| SSE event | 时机 | data 内容 |
|---|---|---|
| `snapshot` | 建立连接/切换时间范围/切换显示条数/浏览器自动重连后立即发送 | 当前时间窗最近 `limit` 条日志的完整快照；包含 `events`、`cursor`、`reset: true`、`counts`、`stats`、`site`、`limit`、`cutoff`、`updated` |
| `update` | 跟随进程收到的新公网 IP 事件；先注册订阅再生成快照，快照期间到达的事件也会补发并去重 | 新增事件增量，最多 `limit` 条；`events` 仅含新增事件，`reset: false`，携带最新 `cursor`、`cutoff`、`updated` 和全窗 `stats` |
| `tick` | 每 10 秒发送一次心跳/时间窗更新 | `{"cutoff":<毫秒时间戳>,"updated":<毫秒时间戳>,"stats":{...}}`，前端更新统计并移除超过当前时间窗的旧事件，不播放动画 |

每个时间窗的 `events` 流水最多返回最近 `limit` 条（页面可选 `100`、`500`、`2000`，默认 `100`），但 `stats`（`total`、`allow`、`blocked`、`unique_sources`）和 `counts` 按整个时间窗的全部公网 IP 事件计算，不受流水条数限制；SSE 连接会随新事件和 `tick` 维护滑动时间窗统计。页面顶部的放行、拦截、独立来源指标读取服务端全窗 `stats`；右侧活跃来源榜仍基于当前展示的流水统计，不是全窗统计。

REST `/api/events` 的快照同样包含全窗 `stats` 和 `counts`，`events` 受 `limit=100|500|2000` 限制（默认 `100`）；带 `cursor` 的增量响应不含 `stats`。无效的 `limit` 返回 `400`。

`id:` 行为最新日志的 journal 游标；浏览器 `EventSource` 断线会自动重连，重连后收到新的 `snapshot` 快照作为基准。订阅者处理过慢（队列满）或断开时，服务端移除该订阅，客户端应通过 `EventSource` 自动重连恢复。

`/api/events` REST 快照 + `cursor` 增量接口仍然保留，供脚本或兼容客户端使用：

```text
GET /api/events?window=1h                 首次快照（默认 limit=100）
GET /api/events?window=1h&limit=500       首次快照，最多返回最近 500 条
GET /api/events?window=1h&cursor=<cursor> 仅返回游标后的新增事件
```

无效游标或异常积压时 REST 返回 `reset: true` 快照；网页看板使用 SSE，不再轮询 REST。

Nginx 反向代理需要为 SSE 关闭缓冲并延长读取超时（否则默认配置会缓冲或 10 秒超时断开）：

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

服务端会发送 `X-Accel-Buffering: no` 和使用 `Transfer-Encoding: chunked`，但 Nginx 仍应按上面配置关闭代理缓冲。

## 地图与日志说明

地图使用 [Natural Earth](https://www.naturalearthdata.com/about/terms-of-use/) 的公有领域陆地数据。归属地及地图坐标来自 DB-IP Lite，均为估算。每个时间窗口的流水 `events` 最多返回最近 `limit` 条日志（页面可选 100 / 500 / 2000），`stats` 统计覆盖整个时间窗全部公网 IP 事件；SSE 增量只推送连接期间新出现的公网 IP 日志，不代表全量连接数或带宽。只有新增事件会播放流动动画；光点亮度按事件年龄在浏览器端连续衰减，超过 60 秒保持最低亮度。

`fwlog` 命令和网页日志解析会忽略局域网常见的 UDP 系统发现/广播噪声：67/68（DHCP）、137/138（NetBIOS）、546/547（DHCPv6）、1900（SSDP）、3702（WS-Discovery）、5353（mDNS）、5355（LLMNR）；只要源端口或目标端口命中即忽略。

后端只在存在 SSE 订阅连接时启动共享的 `journalctl` 跟随进程，最后一个浏览器/SSE 订阅断开后自动结束；没有访问时不会持续运行日志跟随任务。系统日志由 systemd-journald 持久化到 `/var/log/journal`，容量上限 100MB，保留 30 天，单文件 20MB，按 7 天轮转。

## 许可与署名

- IP Geolocation by [DB-IP](https://db-ip.com)（CC BY 4.0）
- 中文地名词典包含 MaxMind GeoLite2 City Locations 数据：`This product includes GeoLite2 data created by MaxMind, available from https://www.maxmind.com`（CC BY-SA 4.0）
- 中文城市别名补充自 [GeoNames](https://www.geonames.org/)（CC BY 4.0）
- 地图陆地数据来自 [Natural Earth](https://www.naturalearthdata.com/)（Public Domain）
- 网络分类数据来自 [PeeringDB](https://www.peeringdb.com/)，按 PeeringDB Terms 使用
