# ipdetail

离线 IPv4/IPv6 城市、运营商、ASN 和机构分类查询。查询不上传 IP。机构类型不等于用户线路类型；城市为估算位置。

Debian 13：安装 `python3-maxminddb curl jq gzip`，在 `/usr/share/GeoIP/` 放置自行取得的 [MaxMind GeoLite2](https://dev.maxmind.com/geoip/geolite2-free-geolocation-data/) `GeoLite2-City.mmdb` 和 `GeoLite2-ASN.mmdb`。这两份库由使用者按许可单独更新。用 root 在项目目录执行：

```sh
bash update.sh
sh install.sh
ipdetail 1.1.1.1 2400:3200::1
```

`bash update.sh` 更新 [ip2region](https://github.com/lionsoul2014/ip2region)、[PeeringDB](https://www.peeringdb.com/) 和当月 [IP Geolocation by DB-IP](https://db-ip.com/db/download/ip-to-city-lite)（City Lite，CC BY 4.0）。当月库未发布或下载校验失败时保留已有数据。数据库不随源码分发。

可选日志命令 `fwlog 20`、`fwlog today allow`、`fwlog top drop`、`fwlog stat` 需要本机已有 NFT-ALLOW、NFT-NONCN4、NFT-IPV6、NFT-DEFAULT 日志及相应读取权限。安装会替换同名命令，不调整防火墙。