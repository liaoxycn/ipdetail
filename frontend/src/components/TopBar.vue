<script setup>
import { onMounted, ref } from 'vue'
import { fetchVisitor } from '../api.js'

defineProps({
  view: { type: String, default: 'query' },
})

const visitor = ref('···')
const failed = ref(false)

onMounted(async () => {
  try {
    const data = await fetchVisitor()
    visitor.value = data.ip || '—'
  } catch {
    failed.value = true
    visitor.value = '—'
  }
})
</script>

<template>
  <header class="topbar">
    <div class="topbar-inner">
      <a class="brand" href="/" aria-label="IP DETAIL 地址查询">
        <span class="brand-mark">IP</span>
        <span class="brand-name">DETAIL</span>
        <span class="brand-tag">NETWORK ATLAS</span>
      </a>
      <nav class="main-nav" aria-label="主导航">
        <a href="/" class="nav-link" :class="{ active: view === 'query' }">地址查询</a>
        <a href="/fwlog" class="nav-link" :class="{ active: view === 'traffic' }">流量观测</a>
      </nav>
      <div class="visitor-box" :title="failed ? '无法获取访客地址' : '服务器看到的访客地址'">
        <span class="visitor-label">VISITOR IP</span>
        <code class="visitor-ip">{{ visitor }}</code>
      </div>
    </div>
  </header>
</template>
