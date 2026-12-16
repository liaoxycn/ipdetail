<script setup>
import { onBeforeUnmount, onMounted, ref, watch } from 'vue'
import { formatCoordinate, formatEventTime } from '../format.js'

const props = defineProps({
  mode: { type: String, default: 'query' },
  points: { type: Array, default: () => [] },
  events: { type: Array, default: () => [] },
  arrivals: { type: Array, default: () => [] },
  site: { type: Array, default: null },
  epoch: { type: Number, default: 0 },
})

const wrap = ref(null)
const canvas = ref(null)
const mapError = ref(false)
const dragging = ref(false)
const hoveringPoint = ref(false)
const selectedEvent = ref(null)

let ctx = null
let bgCanvas = null
let bgCtx = null
let landPath = null
let observer = null
let resizeHandler = null
let cssWidth = 0
let cssHeight = 0
let dpr = 1
let layout = { x: 0, y: 0, w: 1, h: 1 }
let staticPoints = []
let visibleIds = new Set()
let flights = []
let raf = 0
let lastPaint = -Infinity
let disposed = false
let reduceMotion = false

const view = { scale: 1, panX: 0, panY: 0 }
const pointers = new Map()
let dragLast = null
let lastPinch = null
let pressInfo = null

const MIN_ZOOM = 1
const MAX_ZOOM = 8
const ZOOM_STEP = 1.4
const FADE_MS = 60_000
const FLIGHT_MS = 4200
const FLIGHT_LIMIT = 48
const ARC_BUCKETS = 12
const TRAFFIC_COLORS = ['#38e8ff', '#ff5a6e']

let landData
let landPromise = null

function eventColor(tag) {
  return tag === 'ALLOW' ? TRAFFIC_COLORS[0] : TRAFFIC_COLORS[1]
}

function freshness(timestamp, now) {
  const age = Math.max(0, now - timestamp)
  return Math.max(0, 1 - age / FADE_MS)
}

function loadLand() {
  if (!landPromise) {
    landPromise = fetch('/land.geojson')
      .then((response) => {
        if (!response.ok) throw new Error('map load failed')
        return response.json()
      })
      .then((data) => {
        landData = data
        return data
      })
      .catch(() => {
        landData = null
        return null
      })
  }
  return landPromise
}

async function ensureLand() {
  if (landData !== undefined) {
    mapError.value = !landData
    if (landData) {
      buildLandPath()
      schedule(true)
    }
    return
  }
  const data = await loadLand()
  if (disposed) return
  mapError.value = !data
  if (data) {
    buildLandPath()
    schedule(true)
  }
}

function computeLayout(width, height) {
  const maxWidth = width * 0.97
  const maxHeight = height * 0.93
  const mapWidth = Math.min(maxWidth, maxHeight * 2)
  const mapHeight = mapWidth / 2
  return {
    x: (width - mapWidth) / 2,
    y: (height - mapHeight) / 2,
    w: mapWidth,
    h: mapHeight,
  }
}

function project(lon, lat) {
  return [
    layout.x + ((Number(lon) + 180) / 360) * layout.w,
    layout.y + ((90 - Number(lat)) / 180) * layout.h,
  ]
}

function mapCenter() {
  return [layout.x + layout.w / 2, layout.y + layout.h / 2]
}

function viewPoint(point) {
  const [cx, cy] = mapCenter()
  return [
    (point[0] - cx) * view.scale + cx + view.panX,
    (point[1] - cy) * view.scale + cy + view.panY,
  ]
}

function axisBounds(start, size, viewport) {
  const end = start + size
  if (size <= viewport) {
    return { min: -start, max: viewport - end }
  }
  return { min: viewport - end, max: -start }
}

function clampPan() {
  if (!cssWidth || !cssHeight || layout.w <= 0) return
  const [cx, cy] = mapCenter()
  const scale = view.scale
  const left = cx + (layout.x - cx) * scale
  const top = cy + (layout.y - cy) * scale
  const width = layout.w * scale
  const height = layout.h * scale
  const xb = axisBounds(left, width, cssWidth)
  const yb = axisBounds(top, height, cssHeight)
  view.panX = Math.min(xb.max, Math.max(xb.min, view.panX))
  view.panY = Math.min(yb.max, Math.max(yb.min, view.panY))
}

function panBy(dx, dy) {
  if (!Number.isFinite(dx) || !Number.isFinite(dy) || (!dx && !dy)) return
  view.panX += dx
  view.panY += dy
  clampPan()
  schedule(true)
}

function zoomAt(localX, localY, factor) {
  if (!Number.isFinite(factor) || factor <= 0) return
  const current = view.scale
  const next = Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, current * factor))
  if (next <= MIN_ZOOM + 0.0001) {
    view.scale = 1
    view.panX = 0
    view.panY = 0
    schedule(true)
    return
  }
  if (Math.abs(next - current) < 0.0001) return
  const [cx, cy] = mapCenter()
  const bx = (localX - cx - view.panX) / current + cx
  const by = (localY - cy - view.panY) / current + cy
  view.scale = next
  view.panX = localX - cx - (bx - cx) * next
  view.panY = localY - cy - (by - cy) * next
  clampPan()
  schedule(true)
}

function zoomBy(factor) {
  zoomAt(cssWidth / 2, cssHeight / 2, factor)
}

function resetView() {
  view.scale = 1
  view.panX = 0
  view.panY = 0
  schedule(true)
}

function localPoint(event) {
  if (!canvas.value) return [0, 0]
  const rect = canvas.value.getBoundingClientRect()
  return [event.clientX - rect.left, event.clientY - rect.top]
}

function pinchState() {
  const values = [...pointers.values()]
  if (values.length < 2) return null
  const [a, b] = values
  const dx = a.x - b.x
  const dy = a.y - b.y
  return {
    distance: Math.hypot(dx, dy) || 1,
    midX: (a.x + b.x) / 2,
    midY: (a.y + b.y) / 2,
  }
}

function hitTestPoint(localX, localY) {
  if (props.mode !== 'traffic') return null
  const threshold = 14
  let bestDistance = threshold * threshold
  let best = null
  for (const item of staticPoints) {
    if (!item || !Array.isArray(item.point) || item.point.length < 2) continue
    const [x, y] = viewPoint(project(item.point[0], item.point[1]))
    const dx = x - localX
    const dy = y - localY
    const distance = dx * dx + dy * dy
    if (distance <= bestDistance) {
      bestDistance = distance
      best = item
    }
  }
  return best?.event || null
}

function updateHover(event) {
  if (!canvas.value) return
  if (props.mode !== 'traffic' || event.pointerType === 'touch') {
    hoveringPoint.value = false
    return
  }
  const [x, y] = localPoint(event)
  hoveringPoint.value = Boolean(hitTestPoint(x, y))
}

function selectPointAt(localX, localY) {
  if (props.mode !== 'traffic') return
  const event = hitTestPoint(localX, localY)
  selectedEvent.value = event
  hoveringPoint.value = Boolean(event)
  schedule(true)
}

function onPointerLeave() {
  hoveringPoint.value = false
}

function endpointLabel(event) {
  if (!event) return '—'
  const protocol = event.protocol || '—'
  return event.port ? `${protocol} / ${event.port}` : protocol
}

function tagDescription(tag) {
  switch (tag) {
    case 'ALLOW':
      return '放行 (ALLOW)'
    case 'NONCN4':
      return '非中国大陆来源拦截 (NONCN4)'
    case 'IPV6':
      return 'IPv6 入站拦截 (IPV6)'
    case 'DEFAULT':
      return '未开放端口拦截 (DEFAULT)'
    default:
      return tag || '—'
  }
}

function onPointerDown(event) {
  if (!canvas.value) return
  if (event.pointerType === 'mouse' && event.button !== 0) return
  event.preventDefault()
  pointers.set(event.pointerId, { x: event.clientX, y: event.clientY })
  try {
    canvas.value.setPointerCapture(event.pointerId)
  } catch {
    // Pointer capture is best-effort; dragging still works while over the canvas.
  }
  if (pointers.size === 1) {
    dragLast = { x: event.clientX, y: event.clientY }
    lastPinch = null
    pressInfo = {
      id: event.pointerId,
      startX: event.clientX,
      startY: event.clientY,
      moved: false,
    }
    dragging.value = true
    hoveringPoint.value = false
  } else if (pointers.size === 2) {
    if (pressInfo) pressInfo.moved = true
    dragLast = null
    lastPinch = pinchState()
  }
}

function onPointerMove(event) {
  if (!canvas.value) return
  if (!pointers.has(event.pointerId)) {
    if (props.mode === 'traffic' && event.pointerType !== 'touch') updateHover(event)
    return
  }
  event.preventDefault()
  pointers.set(event.pointerId, { x: event.clientX, y: event.clientY })

  if (pointers.size >= 2) {
    if (pressInfo) pressInfo.moved = true
    const current = pinchState()
    if (current && lastPinch) {
      panBy(current.midX - lastPinch.midX, current.midY - lastPinch.midY)
      const rect = canvas.value.getBoundingClientRect()
      zoomAt(
        current.midX - rect.left,
        current.midY - rect.top,
        current.distance / lastPinch.distance,
      )
      lastPinch = current
    }
    return
  }

  if (!dragging.value || !dragLast) return
  if (pressInfo && pressInfo.id === event.pointerId && !pressInfo.moved) {
    const moved = Math.hypot(
      event.clientX - pressInfo.startX,
      event.clientY - pressInfo.startY,
    )
    if (moved <= 4) return
    pressInfo.moved = true
    const totalDx = event.clientX - pressInfo.startX
    const totalDy = event.clientY - pressInfo.startY
    dragLast = { x: event.clientX, y: event.clientY }
    panBy(totalDx, totalDy)
    return
  }
  const dx = event.clientX - dragLast.x
  const dy = event.clientY - dragLast.y
  dragLast = { x: event.clientX, y: event.clientY }
  panBy(dx, dy)
}

function onPointerUp(event) {
  if (!pointers.has(event.pointerId)) return
  const isClick =
    event.type === 'pointerup' &&
    pointers.size === 1 &&
    pressInfo &&
    pressInfo.id === event.pointerId &&
    !pressInfo.moved
  const [localX, localY] = isClick ? localPoint(event) : [0, 0]
  pointers.delete(event.pointerId)
  if (canvas.value?.hasPointerCapture?.(event.pointerId)) {
    try {
      canvas.value.releasePointerCapture(event.pointerId)
    } catch {
      // Ignore capture release errors.
    }
  }
  if (isClick) selectPointAt(localX, localY)

  if (pointers.size === 1) {
    const remaining = [...pointers.values()][0]
    dragLast = { x: remaining.x, y: remaining.y }
    dragging.value = true
    lastPinch = null
    pressInfo = null
  } else if (pointers.size === 0) {
    dragLast = null
    lastPinch = null
    pressInfo = null
    dragging.value = false
    if (event.type === 'pointerup' && event.pointerType !== 'touch') updateHover(event)
  } else {
    pressInfo = null
    lastPinch = pinchState()
  }
}

function onWheel(event) {
  if (!canvas.value) return
  let delta = event.deltaY
  if (event.deltaMode === 1) delta *= 16
  else if (event.deltaMode === 2) delta *= cssHeight
  const factor = Math.exp(-delta * 0.0015)
  const [x, y] = localPoint(event)
  zoomAt(x, y, factor)
}

function onDoubleClick(event) {
  const [x, y] = localPoint(event)
  zoomAt(x, y, view.scale >= MAX_ZOOM - 0.01 ? 1 / ZOOM_STEP : ZOOM_STEP * 1.25)
}

function buildLandPath() {
  if (!landData || !Array.isArray(landData.features) || layout.w <= 0) {
    landPath = null
    return
  }
  const path = new Path2D()
  const traceRing = (ring) => {
    if (!Array.isArray(ring) || ring.length < 2) return
    let started = false
    for (const coordinate of ring) {
      if (!Array.isArray(coordinate) || coordinate.length < 2) continue
      const [x, y] = project(coordinate[0], coordinate[1])
      if (!Number.isFinite(x) || !Number.isFinite(y)) continue
      if (!started) {
        path.moveTo(x, y)
        started = true
      } else {
        path.lineTo(x, y)
      }
    }
    if (started) path.closePath()
  }
  for (const feature of landData.features) {
    const geometry = feature?.geometry
    if (!geometry) continue
    if (geometry.type === 'Polygon') {
      for (const ring of geometry.coordinates || []) traceRing(ring)
    } else if (geometry.type === 'MultiPolygon') {
      for (const polygon of geometry.coordinates || []) {
        for (const ring of polygon || []) traceRing(ring)
      }
    }
  }
  landPath = path
}

function renderBackground() {
  if (!bgCtx || cssWidth <= 0 || cssHeight <= 0) return
  bgCtx.setTransform(dpr, 0, 0, dpr, 0, 0)
  bgCtx.clearRect(0, 0, cssWidth, cssHeight)
  const background = bgCtx.createLinearGradient(0, 0, 0, cssHeight)
  background.addColorStop(0, '#0d1d22')
  background.addColorStop(1, '#09151a')
  bgCtx.fillStyle = background
  bgCtx.fillRect(0, 0, cssWidth, cssHeight)
}

function drawWorldMap() {
  if (!ctx) return
  const unit = 1 / Math.max(1, view.scale)
  ctx.fillStyle = '#0c1a1f'
  ctx.fillRect(layout.x, layout.y, layout.w, layout.h)

  ctx.lineWidth = 0.7 * unit
  ctx.strokeStyle = 'rgba(126, 194, 184, 0.10)'
  for (let lon = -150; lon < 180; lon += 30) {
    const [x] = project(lon, 0)
    ctx.beginPath()
    ctx.moveTo(x, layout.y)
    ctx.lineTo(x, layout.y + layout.h)
    ctx.stroke()
  }
  for (let lat = -60; lat <= 60; lat += 30) {
    const [, y] = project(0, lat)
    ctx.beginPath()
    ctx.moveTo(layout.x, y)
    ctx.lineTo(layout.x + layout.w, y)
    ctx.stroke()
  }
  ctx.strokeStyle = 'rgba(126, 194, 184, 0.18)'
  ctx.lineWidth = unit
  ctx.strokeRect(layout.x, layout.y, layout.w, layout.h)

  if (landPath) {
    ctx.fillStyle = '#193538'
    ctx.fill(landPath, 'evenodd')
    ctx.strokeStyle = '#335e5b'
    ctx.lineWidth = 0.75 * unit
    ctx.stroke(landPath)
  }
}

function resize() {
  if (!wrap.value || !canvas.value) return
  const rect = wrap.value.getBoundingClientRect()
  const width = Math.max(1, rect.width)
  const height = Math.max(1, rect.height)
  dpr = Math.min(window.devicePixelRatio || 1, 2)
  cssWidth = width
  cssHeight = height
  canvas.value.width = Math.round(width * dpr)
  canvas.value.height = Math.round(height * dpr)
  ctx = canvas.value.getContext('2d')
  if (!bgCanvas) {
    bgCanvas = document.createElement('canvas')
    bgCtx = bgCanvas.getContext('2d')
  }
  bgCanvas.width = canvas.value.width
  bgCanvas.height = canvas.value.height
  layout = computeLayout(width, height)
  buildLandPath()
  clampPan()
  renderBackground()
  schedule(true)
}

function rebuildPoints() {
  visibleIds = new Set()
  staticPoints = []
  if (props.mode !== 'traffic') return
  const latest = new Map()
  for (const event of props.events) {
    if (!event) continue
    visibleIds.add(event.id)
    if (!Array.isArray(event.point) || event.point.length < 2) continue
    const key = `${event.tag}/${event.point[0]}/${event.point[1]}`
    const previous = latest.get(key)
    if (!previous || event.time > previous.time) {
      latest.set(key, {
        point: event.point,
        time: event.time,
        color: eventColor(event.tag),
        event,
      })
    }
  }
  staticPoints = [...latest.values()]
}

function refreshSelection() {
  if (!selectedEvent.value) return
  const id = selectedEvent.value.id
  selectedEvent.value =
    props.events.find((event) => event && event.id === id) || null
}

function controlPoint(source, target) {
  return [
    (source[0] + target[0]) / 2,
    (source[1] + target[1]) / 2 - Math.min(34, Math.abs(source[0] - target[0]) * 0.06 + 10),
  ]
}

function drawTraffic(nowWall, nowPerf) {
  const unit = 1 / Math.max(1, view.scale)
  const sitePoint = Array.isArray(props.site) && props.site.length >= 2
    ? project(props.site[0], props.site[1])
    : null

  if (sitePoint) {
    for (const color of TRAFFIC_COLORS) {
      for (let bucket = 0; bucket < ARC_BUCKETS; bucket++) {
        const light = bucket / (ARC_BUCKETS - 1)
        let hasPath = false
        ctx.beginPath()
        for (const point of staticPoints) {
          if (point.color !== color) continue
          const pointLight = freshness(point.time, nowWall)
          if (Math.round(pointLight * (ARC_BUCKETS - 1)) !== bucket) continue
          const source = project(point.point[0], point.point[1])
          const control = controlPoint(source, sitePoint)
          ctx.moveTo(source[0], source[1])
          ctx.quadraticCurveTo(control[0], control[1], sitePoint[0], sitePoint[1])
          hasPath = true
        }
        if (!hasPath) continue
        ctx.strokeStyle = color
        ctx.globalAlpha = 0.16 + 0.36 * light
        ctx.lineWidth = (1 + 0.65 * light) * unit
        ctx.stroke()
      }
    }
  }

  for (const point of staticPoints) {
    const [x, y] = project(point.point[0], point.point[1])
    const light = freshness(point.time, nowWall)
    ctx.beginPath()
    ctx.arc(x, y, (1.5 + 3 * light) * unit, 0, Math.PI * 2)
    ctx.fillStyle = point.color
    ctx.globalAlpha = 0.18 + 0.82 * light
    if (light > 0.04) {
      ctx.shadowBlur = 14 * light
      ctx.shadowColor = point.color
    }
    ctx.fill()
    ctx.shadowBlur = 0
  }

  const selected = selectedEvent.value
  if (selected && Array.isArray(selected.point) && selected.point.length >= 2) {
    const [x, y] = project(selected.point[0], selected.point[1])
    ctx.globalAlpha = 1
    ctx.beginPath()
    ctx.arc(x, y, 8 * unit, 0, Math.PI * 2)
    ctx.strokeStyle = '#f1ddb4'
    ctx.lineWidth = 1.5 * unit
    ctx.stroke()
  }

  if (sitePoint) {
    ctx.globalAlpha = 1
    ctx.beginPath()
    ctx.arc(sitePoint[0], sitePoint[1], 4.2 * unit, 0, Math.PI * 2)
    ctx.fillStyle = '#f1ddb4'
    ctx.fill()
    ctx.strokeStyle = '#0b181d'
    ctx.lineWidth = 1.4 * unit
    ctx.stroke()
  }

  if (sitePoint && flights.length) {
    for (const flight of flights) {
      const progress = (nowPerf - flight.started) / FLIGHT_MS
      if (progress < 0 || progress >= 1) continue
      const source = project(flight.point[0], flight.point[1])
      const control = controlPoint(source, sitePoint)
      const inverse = 1 - progress
      const x =
        inverse * inverse * source[0] +
        2 * inverse * progress * control[0] +
        progress * progress * sitePoint[0]
      const y =
        inverse * inverse * source[1] +
        2 * inverse * progress * control[1] +
        progress * progress * sitePoint[1]
      const light = freshness(flight.time, nowWall)
      ctx.globalAlpha = light * Math.min(1, inverse * 4)
      ctx.fillStyle = flight.color
      ctx.beginPath()
      ctx.arc(x, y, (1.6 + 2 * light) * unit, 0, Math.PI * 2)
      if (light > 0.04) {
        ctx.shadowBlur = 10 * light
        ctx.shadowColor = flight.color
      }
      ctx.fill()
      ctx.shadowBlur = 0
    }
  }
  ctx.globalAlpha = 1
  ctx.shadowBlur = 0
}

function drawQuery(nowPerf) {
  const unit = 1 / Math.max(1, view.scale)
  const points = (props.points || []).filter(
    (point) => Array.isArray(point.point) && point.point.length >= 2,
  )
  const selected = points.find((point) => point.selected)
  if (selected) {
    const [x, y] = project(selected.point[0], selected.point[1])
    ctx.save()
    ctx.strokeStyle = 'rgba(255, 197, 107, 0.24)'
    ctx.lineWidth = unit
    ctx.setLineDash([4 * unit, 5 * unit])
    ctx.beginPath()
    ctx.moveTo(x, layout.y)
    ctx.lineTo(x, layout.y + layout.h)
    ctx.moveTo(layout.x, y)
    ctx.lineTo(layout.x + layout.w, y)
    ctx.stroke()
    ctx.restore()
  }

  for (const point of points) {
    const [x, y] = project(point.point[0], point.point[1])
    if (point.selected) {
      const pulse = reduceMotion ? 0 : (Math.sin(nowPerf / 520) + 1) / 2
      ctx.beginPath()
      ctx.arc(x, y, (10 + pulse * 8) * unit, 0, Math.PI * 2)
      ctx.strokeStyle = `rgba(255, 197, 107, ${0.44 - pulse * 0.26})`
      ctx.lineWidth = 1.2 * unit
      ctx.stroke()
      ctx.beginPath()
      ctx.arc(x, y, 4.8 * unit, 0, Math.PI * 2)
      ctx.fillStyle = '#ffc56b'
      ctx.fill()
      ctx.strokeStyle = '#102126'
      ctx.lineWidth = 1.5 * unit
      ctx.stroke()
    } else {
      ctx.beginPath()
      ctx.arc(x, y, 3.4 * unit, 0, Math.PI * 2)
      ctx.fillStyle = 'rgba(255, 197, 107, 0.78)'
      ctx.fill()
      ctx.strokeStyle = '#0c1a1f'
      ctx.lineWidth = unit
      ctx.stroke()
    }
  }
}

function drawQueryLabel() {
  if (!ctx || props.mode !== 'query') return
  const points = (props.points || []).filter(
    (point) => Array.isArray(point.point) && point.point.length >= 2,
  )
  const selected = points.find((point) => point.selected)
  if (!selected || !selected.ip) return
  const [x, y] = viewPoint(project(selected.point[0], selected.point[1]))
  if (x < -20 || x > cssWidth + 20 || y < -20 || y > cssHeight + 20) return
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
  ctx.font = '11px ui-monospace, SFMono-Regular, Menlo, Consolas, monospace'
  const paddingX = 7
  const height = 19
  const width = ctx.measureText(selected.ip).width + paddingX * 2
  let labelX = x + 12
  let labelY = y - height - 10
  if (labelX + width > cssWidth - 6) labelX = x - width - 12
  if (labelY < 6) labelY = y + 12
  labelX = Math.max(6, Math.min(cssWidth - width - 6, labelX))
  labelY = Math.max(6, Math.min(cssHeight - height - 6, labelY))
  ctx.fillStyle = 'rgba(7, 19, 23, 0.92)'
  ctx.fillRect(labelX, labelY, width, height)
  ctx.strokeStyle = 'rgba(255, 197, 107, 0.58)'
  ctx.lineWidth = 1
  ctx.strokeRect(labelX + 0.5, labelY + 0.5, width - 1, height - 1)
  ctx.fillStyle = '#ffe0a0'
  ctx.textBaseline = 'middle'
  ctx.fillText(selected.ip, labelX + paddingX, labelY + height / 2 + 0.5)
}

function paint(nowPerf, nowWall) {
  if (!ctx || cssWidth <= 0) return
  ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
  ctx.globalAlpha = 1
  ctx.shadowBlur = 0
  ctx.clearRect(0, 0, cssWidth, cssHeight)
  if (bgCanvas) ctx.drawImage(bgCanvas, 0, 0, cssWidth, cssHeight)

  ctx.save()
  const [cx, cy] = mapCenter()
  ctx.translate(cx + view.panX, cy + view.panY)
  ctx.scale(view.scale, view.scale)
  ctx.translate(-cx, -cy)
  drawWorldMap()
  if (props.mode === 'traffic') drawTraffic(nowWall, nowPerf)
  else drawQuery(nowPerf)
  ctx.restore()

  ctx.setTransform(dpr, 0, 0, dpr, 0, 0)
  drawQueryLabel()
}

function loop(nowPerf) {
  raf = 0
  if (disposed) return
  const nowWall = Date.now()
  let needs = false

  if (props.mode === 'query') {
    const hasSelected = (props.points || []).some(
      (point) => point.selected && Array.isArray(point.point),
    )
    const interval = reduceMotion ? 500 : 60
    if (lastPaint < 0 || nowPerf - lastPaint >= interval || !hasSelected) {
      paint(nowPerf, nowWall)
      lastPaint = nowPerf
    }
    needs = hasSelected && !reduceMotion
  } else {
    const hadFlights = flights.length > 0
    const interval = hadFlights ? 33 : 180
    let painted = false
    if (lastPaint < 0 || nowPerf - lastPaint >= interval) {
      paint(nowPerf, nowWall)
      lastPaint = nowPerf
      painted = true
    }
    if (hadFlights) {
      const before = flights.length
      flights = flights.filter(
        (flight) => nowPerf - flight.started < FLIGHT_MS && visibleIds.has(flight.id),
      )
      if (!painted && flights.length < before) {
        paint(nowPerf, nowWall)
        lastPaint = nowPerf
      }
    }
    const freshLeft = staticPoints.some((point) => freshness(point.time, Date.now()) > 0)
    needs = flights.length > 0 || freshLeft
  }

  if (needs) raf = requestAnimationFrame(loop)
}

function schedule(immediate = false) {
  if (disposed) return
  if (immediate) lastPaint = -Infinity
  if (!raf) raf = requestAnimationFrame(loop)
}

watch(
  () => props.events,
  () => {
    rebuildPoints()
    refreshSelection()
    schedule(true)
  },
)

watch(
  () => props.arrivals,
  (arrivals) => {
    if (props.mode !== 'traffic' || !Array.isArray(arrivals) || !arrivals.length) return
    const nowPerf = performance.now()
    const nowWall = Date.now()
    const currentIds = new Set(props.events.map((event) => event.id))
    for (const event of arrivals) {
      if (!Array.isArray(event.point) || event.point.length < 2) continue
      if (!currentIds.has(event.id)) continue
      if (flights.some((flight) => flight.id === event.id)) continue
      if (freshness(event.time, nowWall) <= 0) continue
      flights.push({
        id: event.id,
        point: event.point,
        time: event.time,
        color: eventColor(event.tag),
        started: nowPerf,
      })
    }
    if (flights.length > FLIGHT_LIMIT) flights = flights.slice(-FLIGHT_LIMIT)
    schedule(true)
  },
)

watch(
  () => props.points,
  () => schedule(true),
  { deep: true },
)

watch(
  () => props.site,
  () => schedule(true),
  { deep: true },
)

watch(
  () => props.epoch,
  () => {
    flights = []
    rebuildPoints()
    refreshSelection()
    schedule(true)
  },
)

onMounted(() => {
  reduceMotion =
    typeof window.matchMedia === 'function' &&
    window.matchMedia('(prefers-reduced-motion: reduce)').matches
  rebuildPoints()
  resize()
  if (typeof ResizeObserver !== 'undefined') {
    observer = new ResizeObserver(resize)
    observer.observe(wrap.value)
  } else {
    resizeHandler = resize
    window.addEventListener('resize', resizeHandler)
  }
  ensureLand()
})

onBeforeUnmount(() => {
  disposed = true
  pointers.clear()
  dragging.value = false
  if (raf) cancelAnimationFrame(raf)
  if (observer) observer.disconnect()
  if (resizeHandler) window.removeEventListener('resize', resizeHandler)
})
</script>

<template>
  <div ref="wrap" class="atlas-map" :class="{ dragging, 'point-hover': hoveringPoint }">
    <canvas
      ref="canvas"
      role="img"
      :aria-label="mode === 'traffic' ? '防火墙访问来源世界地图' : '查询 IP 坐标世界地图'"
      @pointerdown="onPointerDown"
      @pointermove="onPointerMove"
      @pointerup="onPointerUp"
      @pointercancel="onPointerUp"
      @pointerleave="onPointerLeave"
      @lostpointercapture="onPointerUp"
      @wheel.prevent="onWheel"
      @dblclick.prevent="onDoubleClick"
    >
      地图需要浏览器支持 Canvas。
    </canvas>
    <div class="map-controls" aria-label="地图缩放控制" @pointerdown.stop @wheel.prevent.stop>
      <button type="button" aria-label="放大地图" title="放大地图" @click="zoomBy(ZOOM_STEP)">+</button>
      <button type="button" aria-label="缩小地图" title="缩小地图" @click="zoomBy(1 / ZOOM_STEP)">−</button>
      <button type="button" class="map-reset" aria-label="重置地图视图" title="重置地图视图" @click="resetView">
        重置
      </button>
    </div>
    <div
      v-if="mode === 'traffic' && selectedEvent"
      class="point-detail"
      role="status"
      aria-label="来源 IP 详情"
      @pointerdown.stop
      @wheel.prevent.stop
    >
      <button
        type="button"
        class="point-detail-close"
        aria-label="关闭 IP 详情"
        title="关闭"
        @click="selectedEvent = null"
      >
        ×
      </button>
      <div class="point-detail-ip">{{ selectedEvent.ip }}</div>
      <div class="point-detail-sub">{{ selectedEvent.region || '未知归属' }}</div>
      <dl class="point-detail-grid">
        <div>
          <dt>处置</dt>
          <dd>{{ tagDescription(selectedEvent.tag) }}</dd>
        </div>
        <div>
          <dt>网络类型</dt>
          <dd>{{ selectedEvent.kind || '—' }}</dd>
        </div>
        <div>
          <dt>协议 / 端口</dt>
          <dd>{{ endpointLabel(selectedEvent) }}</dd>
        </div>
        <div>
          <dt>ASN</dt>
          <dd>{{ selectedEvent.asn || '—' }}</dd>
        </div>
        <div>
          <dt>运营商</dt>
          <dd>{{ selectedEvent.isp || '—' }}</dd>
        </div>
        <div>
          <dt>机构</dt>
          <dd>{{ selectedEvent.organization || '—' }}</dd>
        </div>
        <div>
          <dt>估算坐标</dt>
          <dd>{{ formatCoordinate(selectedEvent.point) }}</dd>
        </div>
        <div>
          <dt>最近出现</dt>
          <dd>{{ formatEventTime(selectedEvent.time) }}</dd>
        </div>
      </dl>
    </div>
    <div v-if="mapError" class="map-error">底图加载失败，仍可查看坐标点。</div>
  </div>
</template>
