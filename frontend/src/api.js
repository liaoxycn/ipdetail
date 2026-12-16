export async function fetchVisitor(signal) {
  const response = await fetch('/api/visitor', { cache: 'no-store', signal })
  const data = await parseJson(response)
  if (!response.ok) throw new Error(data?.error || `请求失败（${response.status}）`)
  return data
}

export function eventsStreamUrl(windowName, limit) {
  const params = new URLSearchParams({ window: windowName })
  if (limit) params.set('limit', String(limit))
  return `/api/events/stream?${params}`
}

export async function fetchEvents(windowName, cursor, signal, limit) {
  const params = new URLSearchParams({ window: windowName })
  if (cursor) params.set('cursor', cursor)
  if (limit) params.set('limit', String(limit))
  const response = await fetch(`/api/events?${params}`, { cache: 'no-store', signal })
  const data = await parseJson(response)
  if (!response.ok) throw new Error(data?.error || `请求失败（${response.status}）`)
  return data
}

export async function lookupIps(ips, signal) {
  const response = await fetch('/api/lookup', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ ips }),
    cache: 'no-store',
    signal,
  })
  const data = await parseJson(response)
  if (!response.ok) throw new Error(data?.error || `请求失败（${response.status}）`)
  return data
}

async function parseJson(response) {
  try {
    return await response.json()
  } catch {
    return null
  }
}

export function parseIpInput(value) {
  const seen = new Set()
  const ips = []
  for (const token of String(value || '').split(/[\s,，;；]+/)) {
    const item = token.trim()
    if (!item) continue
    const key = item.toLowerCase()
    if (seen.has(key)) continue
    seen.add(key)
    ips.push(item)
  }
  return ips
}
