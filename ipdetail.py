#!/usr/bin/python3 -I
import argparse, functools, ipaddress, re, signal
import maxminddb
import mmap, struct

@functools.lru_cache(2)
def _xdb(version):
    with open(f'/usr/share/GeoIP/ip2region_v{version}.xdb','rb') as f:
        return mmap.mmap(f.fileno(),0,access=mmap.ACCESS_READ)

def _region(ip):
    data = _xdb(ip.version)
    addr = ip.packed
    # XDB stores IPv4 boundaries little-endian, IPv6 in network order.
    size = len(addr)
    order = 'little' if size == 4 else 'big'
    stride = size*2+6
    start,end = struct.unpack_from('<II',data,256+int.from_bytes(addr[:2])*8)
    lo,hi = 0,(end-start)//stride
    while start and lo <= hi:
        mid = (lo+hi)//2
        pos = start+mid*stride
        if int(ip) < int.from_bytes(data[pos:pos+size],order):
            hi = mid-1
        elif int(ip) > int.from_bytes(data[pos+size:pos+2*size],order):
            lo = mid+1
        else:
            length,offset = struct.unpack_from('<HI',data,pos+2*size)
            return tuple('' if part in ('0','Reserved') else part for part in data[offset:offset+length].decode().split('|'))
    return ('',)*5

@functools.lru_cache(1)
def _networks():
    with open('/usr/share/GeoIP/peering.tsv') as f:
        return {int(k):v for k,v in (line.rstrip().split('\t') for line in f)}

_TYPES = {'Cable/DSL/ISP':'接入运营商','NSP':'骨干/网络服务商','Network Services':'网络服务','Content':'内容网络','Educational/Research':'教育科研','Enterprise':'企业','Government':'政府','Non-Profit':'非营利机构','Route Collector':'路由采集','Route Server':'路由服务器'}

signal.signal(signal.SIGPIPE, signal.SIG_DFL)

@functools.lru_cache(None)
def db(kind):
    base = 'dbip' if kind == 'dbip' else 'GeoLite2-'+kind
    return maxminddb.open_database('/usr/share/GeoIP/'+base+'.mmdb', maxminddb.MODE_MMAP)

def name(record):
    names = record.get('names', {})
    return names.get('zh-CN') or names.get('en','')

def usage(org):
    if re.search(r'hosting|datacenter|data center|cloud|amazon|digitalocean|hetzner|vultr|ovh|linode|leaseweb|alibaba|tencent|contabo', org, re.I):
        return '疑似云/IDC'
    if re.search(r'telecom|unicom|mobile|broadband|chinanet|comcast|china net|cable|communications', org, re.I):
        return '运营商网(家宽未明)'
    return '类型未知'

@functools.lru_cache(512)
def lookup(ip):
    if not ip.is_global or ip.is_multicast:
        return ('本地/特殊地址','非公网','-','-','-','-',None,'','','')
    city = db('City').get(str(ip)) or {}
    asn, bits = db('ASN').get_with_prefix_len(str(ip))
    network = str(ipaddress.ip_network((ip,bits),strict=False)) if asn else '-'
    asn = asn or {}
    org = asn.get('autonomous_system_organization','-')
    number = 'AS'+str(asn['autonomous_system_number']) if 'autonomous_system_number' in asn else '-'
    parts = [city.get('country',{}), *city.get('subdivisions',[]), city.get('city',{})]
    region = '/'.join(dict.fromkeys(filter(None,map(name,parts)))) or '归属未知'
    loc = city.get('location',{})
    country,province,town,isp,code = _region(ip)
    other = '/'.join(dict.fromkeys(filter(None,(country,province,town))))
    iso = parts[0].get('iso_code')
    conflict = iso and code and iso != code
    if not conflict and (not iso or (town and (code == 'CN' or not name(parts[-1]))) or (province and not name(parts[-1]) and len(parts)==2)) and other:
        region,other = other,region
        source = 'ip2region'
    else:
        source = 'GeoLite2'
    if conflict:
        region += ' (库间不一致)'
    category = _networks().get(asn.get('autonomous_system_number'))
    kind = '、'.join(_TYPES.get(t,t) for t in category.split(',')) if category else usage(org+' '+isp)
    if conflict:
        isp = ''
    if not town or not name(parts[-1]) or conflict:
        record = db('dbip').get(str(ip)) or {}
        alt = record.get('country',{})
        city_name = name(record.get('city',{}))
        if city_name and alt.get('iso_code') == iso and iso and not name(parts[-1]) and source == 'GeoLite2':
            labels = [name(parts[0]), *map(name,record.get('subdivisions',[])),city_name]
            region = '/'.join(dict.fromkeys(filter(None,labels)))
            source = 'DB-IP Lite'
            if conflict:
                region += ' (库间不一致)'
    if not category and kind == '类型未知' and re.search('电信|移动|联通|广电',isp):
        kind = '运营商网(家宽未明)'
    return region,kind,number,org,network,loc.get('time_zone','-'),loc.get('accuracy_radius'),isp,source,category or ''

def detail(ip):
    region,kind,asn,org,net,tz,radius,isp,source,category = lookup(ip)
    print(f'IP：{ip} (IPv{ip.version})\n归属：{region} {source}')
    if isp:
        print(f'运营机构 (ip2region)：{isp}')
    if ip.is_global and not ip.is_multicast:
        extra = db('dbip').get(str(ip)) or {}
        labels = [name(extra.get('country',{})), *map(name,extra.get('subdivisions',[])),name(extra.get('city',{}))]
        print('IP Geolocation by DB-IP (https://db-ip.com)：', '/'.join(dict.fromkeys(filter(None,labels))) or '未知')
        print('DB-IP 国家代码：', extra.get('country',{}).get('iso_code','-'))
    label = 'PeeringDB: '+category if category else '名称推测' if kind not in ('类型未知','非公网') else ''
    print(f'网络：{kind} {label}\nASN：{asn}  {org}\nASN 网段：{net}\n时区 (GeoLite2)：{tz}')
    if radius is not None and source == 'GeoLite2':
        print(f'定位半径估计：{radius} km')

def brief(ip):
    region,kind,asn,org,_,_,_,isp,_,_ = lookup(ip)
    if isp and isp != org:
        kind = isp+' '+kind
    return f'{ip}  {region}  {kind}  {asn} {org}'.rstrip(' -')

def query():
    parser = argparse.ArgumentParser(description='离线 GeoLite2、ip2region、PeeringDB；IP Geolocation by DB-IP (https://db-ip.com)')
    parser.add_argument('ip', nargs='+', type=ipaddress.ip_address)
    for ip in parser.parse_args().ip:
        detail(ip)

if __name__ == '__main__':
    query()
