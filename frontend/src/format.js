const pad = (value) => String(value).padStart(2, '0')

export function formatClock(ms) {
  if (!ms) return '--:--:--'
  const date = new Date(ms)
  return `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`
}

export function formatEventTime(ms) {
  if (!ms) return '—'
  const date = new Date(ms)
  const now = new Date()
  const sameDay =
    date.getFullYear() === now.getFullYear() &&
    date.getMonth() === now.getMonth() &&
    date.getDate() === now.getDate()
  const clock = `${pad(date.getHours())}:${pad(date.getMinutes())}:${pad(date.getSeconds())}`
  return sameDay ? clock : `${pad(date.getMonth() + 1)}-${pad(date.getDate())} ${clock}`
}

export function formatCoordinate(point) {
  if (!Array.isArray(point) || point.length < 2) return '—'
  return `${Number(point[0]).toFixed(2)}° / ${Number(point[1]).toFixed(2)}°`
}

export function shortRegion(region) {
  if (!region) return '未知归属'
  const parts = String(region).split('/')
  return parts.length > 2 ? parts.slice(0, 2).join('/') : region
}
