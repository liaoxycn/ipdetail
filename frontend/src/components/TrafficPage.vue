<script setup>
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue'
import AtlasMap from './AtlasMap.vue'
import { eventsStreamUrl } from '../api.js'
import { formatClock, formatEventTime, shortRegion } from '../format.js'

const rangeOptions = [
  { value: '1m', label: '1 分钟' },
  { value: '15m', label: '15 分钟' },
  { value: '1h', label: '1 小时' },
  { value: '24h', label: '24 小时' },
]
const verdictOptions = [
  { value: 'all', label: '全部' },
  { value: 'allow', label: '放行' },
  { value: 'drop', label: '拦截' },
]
const limitOptions = [100, 500, 2000]
const WINDOW_MS = { '1m': 60_000, '15m': 900_000, '1h': 3_600_000, '24h': 86_400_000 }

const range = ref('15m')
const verdict = ref('all')
const events = ref([])
const cursor = ref(null)
const loadedRange = ref(null)
const limit = ref(100)
const site = ref(null)
const arrivals = ref([])
const epoch = ref(0)
const lastUpdated = ref(null)
const stats = ref(null)
const sync = ref({ state: 'loading', text: '连接中' })
const logScroll = ref(null)

let stream = null

const currentRangeLabel = computed(
  () => rangeOptions.find((option) => option.value === range.value)?.label || range.value,
)
const filteredEvents = computed(() => {
  if (verdict.value === 'allow') return events.value.filter((event) => event.tag === 'ALLOW')
  if (verdict.value === 'drop') return events.value.filter((event) => event.tag !== 'ALLOW')
  return events.value
})
const allowCount = computed(
  () => stats.value?.allow ?? events.value.filter((event) => event.tag === 'ALLOW').length,
)
const blockedCount = computed(
  () =>
    stats.value?.blocked ??
    events.value.length - events.value.filter((event) => event.tag === 'ALLOW').length,
)
const sourceCount = computed(
  () => stats.value?.unique_sources ?? new Set(events.value.map((event) => event.ip)).size,
)

const topSources = computed(() => {
  const stats = new Map()
  for (const event of filteredEvents.value) {
    let item = stats.get(event.ip)
    if (!item) {
      item = { ip: event.ip, count: 0, region: event.region, latest: 0, allow: 0, drop: 0 }
      stats.set(event.ip, item)
    }
    item.count += 1
    if (event.tag === 'ALLOW') item.allow += 1
    else item.drop += 1
    if (event.time >= item.latest) {
      item.latest = event.time
      item.region = event.region
    }
  }
  const list = [...stats.values()]
    .sort((a, b) => b.count - a.count || b.latest - a.latest)
    .slice(0, 8)
  const max = list[0]?.count || 1
  return list.map((item) => ({
    ...item,
    steps: Math.max(1, Math.ceil((item.count / max) * 10)),
  }))
})

function sortEvents(list) {
  return list.sort((a, b) => {
    if (b.time !== a.time) return b.time - a.time
    return b.id > a.id ? 1 : b.id < a.id ? -1 : 0
  })
}

function captureAnchor() {
  const scroller = logScroll.value
  if (!scroller || scroller.scrollTop <= 0) return null
  const header = scroller.querySelector('thead')
  const top = header ? header.getBoundingClientRect().bottom : scroller.getBoundingClientRect().top
  for (const row of scroller.querySelectorAll('tbody tr[data-id]')) {
    const rect = row.getBoundingClientRect()
    if (rect.bottom > top) return { id: row.dataset.id, top: rect.top }
  }
  return null
}

async function restoreAnchor(anchor, rangeValue) {
  await nextTick()
  if (!anchor || range.value !== rangeValue) return
  const scroller = logScroll.value
  if (!scroller) return
  const rows = Array.from(scroller.querySelectorAll('tbody tr[data-id]'))
  const row = rows.find((item) => item.dataset.id === anchor.id)
  if (!row) return
  const delta = row.getBoundingClientRect().top - anchor.top
  if (delta) scroller.scrollTop += delta
}

function applyPayload(rangeValue, data, incremental) {
  const baseline = !incremental || data.reset
  const cutoff = data.cutoff ?? data.updated - (WINDOW_MS[rangeValue] || 900_000)
  const nextLimit = data.limit || limit.value || 100
  if (Array.isArray(data.site)) site.value = data.site
  if (data.updated) lastUpdated.value = data.updated
  if (data.stats) stats.value = data.stats
  else if (baseline) stats.value = null

  if (baseline) {
    loadedRange.value = rangeValue
    cursor.value = data.cursor || null
    limit.value = nextLimit
    events.value = sortEvents(data.events.filter((event) => event.time >= cutoff)).slice(0, nextLimit)
    arrivals.value = []
    epoch.value += 1
    nextTick(() => {
      if (logScroll.value) logScroll.value.scrollTop = 0
    })
    return
  }

  if (data.cursor) cursor.value = data.cursor
  limit.value = nextLimit
  const anchor = captureAnchor()
  const known = new Set(events.value.map((event) => event.id))
  const newEvents = []
  for (const event of data.events) {
    if (known.has(event.id) || event.time < cutoff) continue
    known.add(event.id)
    newEvents.push(event)
  }
  const merged = sortEvents(
    events.value.concat(newEvents).filter((event) => event.time >= cutoff),
  ).slice(0, nextLimit)
  const remaining = new Set(merged.map((event) => event.id))
  const animated = newEvents.filter((event) => remaining.has(event.id))
  const changed =
    merged.length !== events.value.length ||
    animated.length > 0 ||
    merged.some((event, index) => events.value[index]?.id !== event.id)
  if (changed) {
    events.value = merged
    arrivals.value = animated
    if (anchor) restoreAnchor(anchor, rangeValue)
  }
}

function applyTick(rangeValue, data) {
  if (data.updated) lastUpdated.value = data.updated
  if (data.stats) stats.value = data.stats
  if (!data.cutoff) return
  const next = events.value.filter((event) => event.time >= data.cutoff)
  if (next.length === events.value.length) return
  const anchor = captureAnchor()
  events.value = next
  const remaining = new Set(next.map((event) => event.id))
  arrivals.value = arrivals.value.filter((event) => remaining.has(event.id))
  if (anchor) restoreAnchor(anchor, rangeValue)
}

function handleStreamEvent(rangeValue, eventName, raw) {
  let data
  try {
    data = JSON.parse(raw)
  } catch {
    return
  }
  if (eventName === 'tick') {
    applyTick(rangeValue, data)
    return
  }
  applyPayload(rangeValue, data, eventName !== 'snapshot')
  sync.value = { state: 'ok', text: '实时连接' }
}

function connectStream() {
  if (stream) {
    stream.close()
    stream = null
  }
  const rangeValue = range.value
  const nextStream = new EventSource(eventsStreamUrl(rangeValue, limit.value))
  stream = nextStream
  sync.value = { state: 'loading', text: '连接中' }
  nextStream.addEventListener('open', () => {
    if (stream !== nextStream) return
    sync.value = { state: 'ok', text: '实时连接' }
  })
  nextStream.addEventListener('snapshot', (event) => {
    if (stream !== nextStream) return
    handleStreamEvent(rangeValue, 'snapshot', event.data)
  })
  nextStream.addEventListener('update', (event) => {
    if (stream !== nextStream) return
    handleStreamEvent(rangeValue, 'update', event.data)
  })
  nextStream.addEventListener('tick', (event) => {
    if (stream !== nextStream) return
    handleStreamEvent(rangeValue, 'tick', event.data)
  })
  nextStream.addEventListener('error', () => {
    if (stream !== nextStream) return
    sync.value = { state: 'error', text: '重连中' }
  })
}

function setRange(value) {
  if (range.value === value) return
  range.value = value
  connectStream()
}

 function setVerdict(value) {
   verdict.value = value
 }

function setLimit(value) {
  if (limit.value === value) return
  limit.value = value
  connectStream()
}

function tagLabel(tag) {
  const labels = {
    ALLOW: '放行',
    NONCN4: '非大陆来源',
    IPV6: 'IPv6 入站',
    DEFAULT: '未开放端口',
  }
  const label = labels[tag]
  return label ? `${tag} · ${label}` : tag || '—'
}

onMounted(() => {
  connectStream()
})

onBeforeUnmount(() => {
  if (stream) {
    stream.close()
    stream = null
  }
})
</script>

<template>
  <div class="view traffic-view">
    <section class="page-head traffic-head">
      <div class="head-copy">
        <p class="kicker">OBSERVATORY / NFTABLES</p>
        <h1>流量观测</h1>
        <p class="lede">查看公网访问的处置结果与来源分布。最近一分钟内的新访问会亮起并缓慢流向观测点。</p>
      </div>
      <div class="traffic-controls">
        <div class="segmented" role="group" aria-label="时间范围">
          <button
            v-for="option in rangeOptions"
            :key="option.value"
            type="button"
            :class="{ active: range === option.value }"
            @click="setRange(option.value)"
          >
            {{ option.label }}
          </button>
        </div>
        <div class="segmented" role="group" aria-label="处置筛选">
          <button
            v-for="option in verdictOptions"
            :key="option.value"
            type="button"
            :class="{ active: verdict === option.value }"
            @click="setVerdict(option.value)"
          >
            {{ option.label }}
          </button>
        </div>
        <div class="segmented" role="group" aria-label="显示条数">
          <button
            v-for="value in limitOptions"
            :key="value"
            type="button"
            :class="{ active: limit === value }"
            :title="`显示最近 ${value} 条流水`"
            @click="setLimit(value)"
          >
            {{ value }}
          </button>
        </div>
      </div>
    </section>

    <section class="metrics-strip" aria-label="时间窗统计">
      <div class="metric">
        <span class="metric-label">放行</span>
        <strong class="metric-value">{{ allowCount }}</strong>
        <span class="metric-note" title="当前时间窗全部事件统计">ALLOW · 全窗</span>
      </div>
      <div class="metric">
        <span class="metric-label">拦截</span>
        <strong class="metric-value">{{ blockedCount }}</strong>
        <span class="metric-note" title="当前时间窗全部事件统计">DROP · 全窗</span>
      </div>
      <div class="metric">
        <span class="metric-label">独立来源</span>
        <strong class="metric-value">{{ sourceCount }}</strong>
        <span class="metric-note" title="当前时间窗全部事件统计">UNIQUE · 全窗</span>
      </div>
      <div class="metric metric-sync">
        <span class="metric-label">同步状态</span>
        <strong class="sync-value" :class="sync.state">
          <i class="sync-dot"></i>{{ sync.text }}
        </strong>
        <span class="metric-note">{{ lastUpdated ? formatClock(lastUpdated) : '--:--:--' }}</span>
      </div>
    </section>

    <section class="traffic-grid">
      <div class="map-frame">
        <div class="map-topline">
          <span>WORLD PLOT / {{ currentRangeLabel }}</span>
          <span>{{ filteredEvents.length }} EVENTS</span>
        </div>
        <AtlasMap
          mode="traffic"
          :events="filteredEvents"
          :arrivals="arrivals"
          :site="site"
          :epoch="epoch"
        />
        <div class="map-bottomline">
          <div class="map-legend">
            <span class="legend-item allow"><i></i>放行</span>
            <span class="legend-item drop"><i></i>拦截</span>
            <span class="legend-item site"><i></i>观测点</span>
          </div>
          <span class="map-note">点击光点查看 IP 详情 · 滚轮缩放 / 拖动平移 · 位置为估算</span>
        </div>
      </div>

      <aside class="panel sources-panel">
        <div class="panel-heading">
          <span class="panel-index">TOP 08</span>
          <h2>活跃来源</h2>
        </div>
        <ol v-if="topSources.length" class="source-list">
          <li v-for="(item, index) in topSources" :key="item.ip" class="source-item">
            <span class="source-rank">{{ String(index + 1).padStart(2, '0') }}</span>
            <div class="source-body">
              <div class="source-line">
                <code class="source-ip">{{ item.ip }}</code>
                <span class="source-count">{{ item.count }}</span>
              </div>
              <div class="source-region" :title="item.region">{{ shortRegion(item.region) }}</div>
              <div class="source-meter" aria-hidden="true">
                <i v-for="n in 10" :key="n" :class="{ on: n <= item.steps }"></i>
              </div>
            </div>
          </li>
        </ol>
        <p v-else class="empty-note">当前筛选下暂无来源。</p>
        <div class="sources-foot">基于当前展示流水统计 · 非全窗统计</div>
      </aside>
    </section>

    <section class="panel ledger">
      <div class="section-head">
        <div class="section-title">
          <span class="panel-index">EVENTS</span>
          <h2>事件流水</h2>
        </div>
        <div class="section-meta">
          <span v-if="stats">全窗统计 {{ stats.total }} 条</span>
          <span>{{ filteredEvents.length }} 条显示</span>
          <button type="button" class="text-button" @click="connectStream">立即刷新</button>
        </div>
      </div>
      <div ref="logScroll" class="log-scroll">
        <table class="data-table log-table">
          <thead>
            <tr>
              <th>时间</th>
              <th>处置</th>
              <th>来源 IP</th>
              <th>归属地</th>
              <th>协议 / 端口</th>
              <th>机构 / ASN</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="event in filteredEvents" :key="event.id" :data-id="event.id">
              <td class="mono time-cell">{{ formatEventTime(event.time) }}</td>
              <td>
                <span class="verdict" :class="event.tag === 'ALLOW' ? 'allow' : 'drop'">
                  <i></i>{{ event.tag === 'ALLOW' ? '放行' : '拦截' }}
                </span>
                <span class="tag-code">{{ tagLabel(event.tag) }}</span>
              </td>
              <td class="mono ip-cell">{{ event.ip }}</td>
              <td :title="event.region">{{ event.region }}</td>
              <td class="mono">{{ event.protocol }} / {{ event.port }}</td>
              <td :title="event.organization">
                <span class="cell-main">{{ event.organization }}</span>
                <span class="cell-sub">{{ event.asn }}</span>
              </td>
            </tr>
            <tr v-if="filteredEvents.length === 0">
              <td colspan="6" class="empty-cell">
                {{ sync.state === 'error' ? '实时连接中断，正在重连。' : '当前时间窗内暂无事件。' }}
              </td>
            </tr>
          </tbody>
        </table>
      </div>
      <div class="ledger-foot">时间窗统计覆盖全部事件 · 流水最多显示最近 {{ limit }} 条 · SSE 服务端实时增量推送</div>
    </section>
  </div>
</template>
