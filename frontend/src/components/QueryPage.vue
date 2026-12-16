<script setup>
import { computed, onBeforeUnmount, ref } from 'vue'
import AtlasMap from './AtlasMap.vue'
import { lookupIps, parseIpInput } from '../api.js'
import { formatClock, formatCoordinate } from '../format.js'

const examples = ['1.1.1.1', '2400:3200::1', '112.95.164.178']
const input = ref('')
const loading = ref(false)
const error = ref('')
const results = ref([])
const queriedAt = ref(null)
const hasQueried = ref(false)
const selectedIp = ref(null)
let controller = null

const parsedIps = computed(() => parseIpInput(input.value))
const successResults = computed(() => results.value.filter((item) => !item.error))
const errorResults = computed(() => results.value.filter((item) => item.error))
const coordinateCount = computed(
  () => successResults.value.filter((item) => Array.isArray(item.point)).length,
)
const queryPoints = computed(() =>
  results.value
    .filter((item) => !item.error && Array.isArray(item.point))
    .map((item) => ({
      ip: item.ip,
      point: item.point,
      region: item.region,
      kind: item.kind,
      selected: item.ip === selectedIp.value,
    })),
)

function selectResult(result) {
  if (!result.error) selectedIp.value = result.ip
}

async function submit() {
  const ips = parsedIps.value
  if (!ips.length) {
    error.value = '请输入至少一个 IPv4 或 IPv6 地址'
    return
  }
  if (ips.length > 100) {
    error.value = '单次最多查询 100 个 IP 地址'
    return
  }
  error.value = ''
  loading.value = true
  if (controller) controller.abort()
  const current = new AbortController()
  controller = current
  try {
    const data = await lookupIps(ips, current.signal)
    results.value = Array.isArray(data.results) ? data.results : []
    hasQueried.value = true
    queriedAt.value = Date.now()
    const firstWithPoint = results.value.find((item) => !item.error && Array.isArray(item.point))
    const first = results.value.find((item) => !item.error)
    selectedIp.value = (firstWithPoint || first)?.ip || null
  } catch (requestError) {
    if (requestError.name !== 'AbortError') {
      error.value = `查询失败：${requestError.message || '网络错误'}`
    }
  } finally {
    if (controller === current) {
      controller = null
      loading.value = false
    }
  }
}

function clearAll() {
  if (controller) controller.abort()
  controller = null
  loading.value = false
  input.value = ''
  error.value = ''
  results.value = []
  queriedAt.value = null
  hasQueried.value = false
  selectedIp.value = null
}

function useExample(ip) {
  input.value = ip
  submit()
}

function onKeydown(event) {
  if (event.key === 'Enter' && (event.ctrlKey || event.metaKey)) {
    event.preventDefault()
    submit()
  }
}

function detailFields(result) {
  return [
    ['运营机构', result.isp || '—'],
    ['分类依据', result.category ? 'PeeringDB' : result.kind === '类型未知' || result.kind === '非公网' ? '—' : '名称推测'],
    ['ASN', result.asn || '—'],
    ['机构', result.organization || '—'],
    ['ASN 网段', result.network || '—'],
    ['时区', result.timezone || '—'],
    ['数据源', result.source || '—'],
    ['估算坐标', formatCoordinate(result.point)],
  ]
}

onBeforeUnmount(() => {
  if (controller) controller.abort()
})
</script>

<template>
  <div class="view query-view">
    <header class="page-head query-head">
      <div class="query-head-left">
        <div class="query-title">
          <p class="kicker">CONSOLE / ADDRESS LOOKUP</p>
          <h1>地址档案</h1>
        </div>
        <p class="query-desc">离线检索 IP 的城市归属、运营商、ASN 与网络机构，在地图上标记估算坐标。</p>
      </div>
      <div class="head-note">
        <span class="note-dot"></span>
        <span>LOCAL DATASETS · 查询不会上传</span>
      </div>
    </header>

    <section class="query-workbench">
      <form class="panel input-panel" @submit.prevent="submit">
        <div class="panel-heading">
          <span class="panel-index">01 / INPUT</span>
          <h2>输入地址</h2>
        </div>
        <label class="field-label" for="ip-input">IPv4 / IPv6 · 每批最多 100 个</label>
        <textarea
          id="ip-input"
          v-model="input"
          class="ip-input"
          rows="8"
          maxlength="8192"
          spellcheck="false"
          autocomplete="off"
          placeholder="1.1.1.1&#10;2400:3200::1"
          @keydown="onKeydown"
        ></textarea>
        <div class="form-meta">
          <span>{{ parsedIps.length }} / 100 已识别</span>
          <span>支持换行、逗号或空格分隔</span>
        </div>
        <div class="form-actions">
          <button type="submit" class="button primary" :disabled="loading">
            {{ loading ? '查询中…' : '执行查询' }}
            <span aria-hidden="true" class="button-arrow">↗</span>
          </button>
          <button type="button" class="button ghost" @click="clearAll">清空</button>
        </div>
        <div class="example-row">
          <span class="example-label">示例</span>
          <button
            v-for="ip in examples"
            :key="ip"
            type="button"
            class="example-chip"
            @click="useExample(ip)"
          >
            {{ ip }}
          </button>
        </div>
        <p v-if="error" class="form-error" role="alert">{{ error }}</p>
        <p class="input-note">快捷键：Ctrl / ⌘ + Enter 执行查询。查询结果来自本地数据库，位置为估算值。</p>
      </form>

      <div class="map-frame query-map">
        <div class="map-topline">
          <span>WORLD PLOT / QUERY</span>
          <span>{{ coordinateCount }} 个坐标点</span>
        </div>
        <AtlasMap mode="query" :points="queryPoints" />
        <div class="map-bottomline">
          <div class="map-legend">
            <span class="legend-item query"><i></i>查询点</span>
          </div>
          <span class="map-note">点击结果行切换高亮 · 滚轮缩放 / 拖动平移 · 非精确坐标</span>
        </div>
      </div>
    </section>

    <section v-if="hasQueried" class="panel ledger">
      <div class="section-head">
        <div class="section-title">
          <span class="panel-index">02 / RESULTS</span>
          <h2>查询结果</h2>
        </div>
        <div class="section-meta">
          <span>{{ successResults.length }} 条有效</span>
          <span v-if="errorResults.length">{{ errorResults.length }} 条无效</span>
          <span v-if="queriedAt">· {{ formatClock(queriedAt) }}</span>
        </div>
      </div>
      <div class="table-scroll">
        <table class="data-table result-table">
          <thead>
            <tr>
              <th>#</th>
              <th>IP 地址</th>
              <th>归属地 / 数据源</th>
              <th>网络类型</th>
              <th>ASN / 机构</th>
              <th>估算坐标</th>
            </tr>
          </thead>
          <tbody>
            <template v-for="(item, index) in results" :key="`${item.ip}-${index}`">
              <tr v-if="item.error" class="result-row error-row">
                <td class="mono index-cell">{{ String(index + 1).padStart(2, '0') }}</td>
                <td class="mono ip-cell">{{ item.ip }}</td>
                <td colspan="4" class="error-cell">{{ item.error }}</td>
              </tr>
              <template v-else>
                <tr
                  class="result-row"
                  :class="{ selected: selectedIp === item.ip }"
                  tabindex="0"
                  @click="selectResult(item)"
                  @keydown.enter="selectResult(item)"
                >
                  <td class="mono index-cell">{{ String(index + 1).padStart(2, '0') }}</td>
                  <td class="mono ip-cell">{{ item.ip }}</td>
                  <td>
                    <span class="cell-main">{{ item.region }}</span>
                    <span class="cell-sub">{{ item.source || '—' }}</span>
                  </td>
                  <td>
                    <span class="cell-main">{{ item.kind }}</span>
                    <span v-if="item.isp" class="cell-sub">{{ item.isp }}</span>
                  </td>
                  <td>
                    <span class="mono cell-main">{{ item.asn }}</span>
                    <span class="cell-sub">{{ item.organization }}</span>
                  </td>
                  <td class="mono coord-cell">{{ formatCoordinate(item.point) }}</td>
                </tr>
                <tr v-if="selectedIp === item.ip" class="detail-row">
                  <td></td>
                  <td colspan="5">
                    <dl class="detail-grid">
                      <div v-for="[label, value] in detailFields(item)" :key="label" class="detail-item">
                        <dt>{{ label }}</dt>
                        <dd>{{ value }}</dd>
                      </div>
                    </dl>
                  </td>
                </tr>
              </template>
            </template>
          </tbody>
        </table>
      </div>
      <div class="ledger-foot">点击任意有效结果行查看完整字段，并在地图上高亮对应坐标。</div>
    </section>

    <div v-else class="empty-strip">
      <span class="empty-index">02 / RESULTS</span>
      <span>输入地址并执行查询后，详细字段与地图坐标会显示在这里。</span>
    </div>
  </div>
</template>
