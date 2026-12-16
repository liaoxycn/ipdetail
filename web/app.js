const $ = (id) => document.getElementById(id);
const state = { events: [], window: '15m', verdict: 'all' };
const esc = (v) => String(v ?? '').replace(/[&<>"']/g, c => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));
const fmtTime = (ms) => new Date(ms).toLocaleTimeString([], {hour:'2-digit', minute:'2-digit', second:'2-digit'});

let animation = 0;
let seen = new Set();
const backdrop = document.createElement('canvas');
function drawMap(events) {
  cancelAnimationFrame(animation);
  const canvas = $('map'), ctx = canvas.getContext('2d'), w = canvas.width, h = canvas.height;
  ctx.clearRect(0,0,w,h); ctx.fillStyle = '#0a1729'; ctx.fillRect(0,0,w,h);
  const project = ([lon,lat]) => [(lon + 180) * w / 360, (90 - lat) * h / 180];
  const land = window.__land;
  if (land) { ctx.beginPath(); ctx.strokeStyle = '#284463'; ctx.fillStyle = '#10253d'; ctx.lineWidth = 1;
    for (const feature of land.features) { for (const polygon of feature.geometry.type === 'Polygon' ? [feature.geometry.coordinates] : feature.geometry.coordinates) { for (const ring of polygon) { ring.forEach((p,i) => { const q=project(p); i ? ctx.lineTo(...q) : ctx.moveTo(...q); }); ctx.closePath(); } } } ctx.fill(); ctx.stroke(); }
  ctx.strokeStyle = 'rgba(89,160,255,.08)'; ctx.lineWidth = 1;
  for (let lon=-180; lon<=180; lon+=30) { const x=project([lon,0])[0]; ctx.beginPath(); ctx.moveTo(x,0); ctx.lineTo(x,h); ctx.stroke(); }
  for (let lat=-60; lat<=60; lat+=30) { const y=project([0,lat])[1]; ctx.beginPath(); ctx.moveTo(0,y); ctx.lineTo(w,y); ctx.stroke(); }
  const o = window.__site ? project(window.__site) : null;
  const points = [...new Map(events.filter(e => e.point).map(e => [`${e.tag}/${e.point}`, e])).values()];
  if (route === 'fwlog' && o) for (const e of points) { const p=project(e.point); ctx.beginPath(); ctx.moveTo(...p); ctx.quadraticCurveTo((o[0]+p[0])/2, (o[1]+p[1])/2-30, ...o); ctx.strokeStyle=e.tag==='ALLOW'?'rgba(78,242,207,.38)':'rgba(255,129,151,.4)'; ctx.lineWidth=1.4; ctx.stroke(); }
  for (const e of points) { const p=project(e.point); ctx.beginPath(); ctx.arc(...p, e.tag==='ALLOW'?3.5:3, 0, Math.PI*2); ctx.fillStyle=e.tag==='QUERY'?'#a5c9ff':e.tag==='ALLOW'?'#4ef2cf':'#ff8197'; ctx.shadowBlur=12; ctx.shadowColor=ctx.fillStyle; ctx.fill(); ctx.shadowBlur=0; }
  if (o) { ctx.beginPath(); ctx.arc(...o,5,0,Math.PI*2); ctx.fillStyle='#a5c9ff'; ctx.fill(); }
  if (route !== 'fwlog') return;
  const arrivals = events.slice(0, 36).filter(e => e.point && !seen.has(e.id));
  seen = new Set(events.map(e => e.id));
  if (!o || !arrivals.length || matchMedia('(prefers-reduced-motion: reduce)').matches) return;
  backdrop.width = w; backdrop.height = h;
  backdrop.getContext('2d').drawImage(canvas, 0, 0);
  const start = performance.now();
  function frame(now) {
    const t = Math.max(0, Math.min(1, (now-start)/1400)), u = 1-t;
    ctx.drawImage(backdrop, 0, 0);
    if (t >= 1) return;
    for (const e of arrivals) {
      const [x,y] = project(e.point), [ox,oy] = o;
      ctx.beginPath();
      ctx.arc(u*x+t*ox, u*y+t*oy-60*u*t, 2.8, 0, Math.PI*2);
      ctx.fillStyle = e.tag === 'ALLOW' ? '#4ef2cf' : '#ff8197';
      ctx.fill();
    }
    animation = requestAnimationFrame(frame);
  }
  animation = requestAnimationFrame(frame);
}
function render() {
  const events = state.events.filter(e => state.verdict==='all' || (state.verdict==='allow' ? e.tag==='ALLOW' : e.tag!=='ALLOW'));
  if (route !== 'fwlog') { if($('map')) drawMap(state.queryResults || []); return; }
  $('allowed').textContent = state.events.filter(e=>e.tag==='ALLOW').length;
  $('blocked').textContent = state.events.filter(e=>e.tag!=='ALLOW').length;
  $('sources').textContent = new Set(state.events.map(e=>e.ip)).size;
  $('events').innerHTML = events.map(e => `<tr><td>${fmtTime(e.time)}</td><td class="${e.tag==='ALLOW'?'allow':'drop'}">${e.tag==='ALLOW'?'放行':'拦截'}</td><td><code>${esc(e.ip)}</code></td><td>${esc(e.region)}</td><td>${esc(e.protocol)} / ${esc(e.port)}</td><td>${esc(e.isp || e.organization)}<br><small>${esc(e.asn)}</small></td></tr>`).join('') || '<tr><td colspan="6">暂无记录</td></tr>';
  drawMap(events);
}
let refresh = 0;
const route = location.pathname === '/fwlog' ? 'fwlog' : 'query';
function showVisitor() {
  const el = $('visitor');
  if (!el) return;
  fetch('/api/visitor', {cache:'no-store'}).then(r=>r.json()).then(d=>{ el.textContent=d.ip||'未知'; }).catch(()=>{ el.textContent='未知'; });
}
async function load() {
  const request = ++refresh;
  if (route !== 'fwlog') return;
  $('status').textContent = '同步中…';
  try {
    const r = await fetch(`/api/events?window=${encodeURIComponent(state.window)}`, {cache:'no-store'});
    const data = await r.json();
    if (!r.ok) throw new Error(data.error);
    if (request !== refresh) return;
    state.events = data.events.reverse();
    window.__site = data.site;
    render();
    $('status').textContent = `更新于 ${fmtTime(data.updated)}`;
  } catch (e) {
    if (request === refresh) $('status').textContent = '读取失败：' + e.message;
  }
}
function renderResults(results) {
  state.queryResults = results.filter(r => r.point).map(r => ({id:r.ip,tag:'QUERY',point:r.point}));
  $('results').innerHTML=results.map(r => r.error ? `<details open><summary>${esc(r.ip)}</summary><p>${esc(r.error)}</p></details>` : `<details><summary><code>${esc(r.ip)}</code> · ${esc(r.region)}</summary><dl>${[['归属',r.region],['网络类型',r.kind],['运营机构',r.isp],['ASN',`${r.asn} ${r.organization}`],['网络段',r.network],['时区',r.timezone],['DB-IP',r.dbip],['数据源',r.source],['估算经度 / 纬度',r.point?.join(', ')||'无坐标']].map(([k,v])=>`<dt>${k}</dt><dd>${esc(v||'—')}</dd>`).join('')}</dl></details>`).join('');
  if (route !== 'fwlog') drawMap(state.queryResults);
}
if ($('window')) $('window').onchange=e=>{state.window=e.target.value;load()};
if ($('verdict')) $('verdict').onchange=e=>{state.verdict=e.target.value;render()};
if ($('lookup')) $('lookup').onsubmit=async e=>{e.preventDefault(); const values=[...new Set($('ips').value.split(/[\s,，]+/).map(x=>x.trim()).filter(Boolean))]; $('lookup-status').textContent='查询中…'; try { const r=await fetch('/api/lookup',{method:'POST',headers:{'Content-Type':'application/json'},body:JSON.stringify({ips:values})}); const d=await r.json(); if(!r.ok) throw Error(d.error); renderResults(d.results); $('lookup-status').textContent=`完成 ${d.results.length} 条`; } catch(x) { $('lookup-status').textContent=x.message; } };
(async () => {
  showVisitor();
  try {
    const r = await fetch('/land.geojson');
    if (!r.ok) throw new Error('地图加载失败');
    window.__land = await r.json();
  } catch {
    const note = document.querySelector('.map small');
    if (note) note.textContent = '底图加载失败，仍可查看估算坐标点及查询结果。';
  }
  if (route === 'fwlog') {
    await load();
    setInterval(load, 10000);
  } else {
    drawMap(state.queryResults || []);
  }
})();
