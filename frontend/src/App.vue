<script setup>
import TopBar from './components/TopBar.vue'
import QueryPage from './components/QueryPage.vue'
import TrafficPage from './components/TrafficPage.vue'

const view = window.location.pathname === '/fwlog' ? 'traffic' : 'query'
</script>

<template>
  <div class="app-shell">
    <TopBar :view="view" />
    <main class="page-shell">
      <TrafficPage v-if="view === 'traffic'" />
      <QueryPage v-else />
    </main>
    <footer class="site-footer">
      <div class="site-footer-inner">
        <span>LOCAL DATASETS · 查询不会上传 IP</span>
        <span>
          IP Geolocation by
          <a href="https://db-ip.com/" target="_blank" rel="noreferrer">DB-IP</a>
          · 底图
          <a href="https://www.naturalearthdata.com/" target="_blank" rel="noreferrer">Natural Earth</a>
        </span>
      </div>
    </footer>
  </div>
</template>
