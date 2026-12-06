<script setup>
defineProps({ name: String, solid: Boolean })
</script>

<template>
  <svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">
    <path v-if="name === 'edit'" d="M5 16v3h3L19 8l-3-3Zm9-9 3 3" />
    <path v-else-if="name === 'pen-nib'" d="m16 3 5 5-3 3-5-5ZM13 6l-6 2-4 13 13-4 2-6M3 21l7-7m0 0a2 2 0 1 0 4 0 2 2 0 1 0-4 0" />
    <path v-else-if="name === 'folder'" d="M3 19V5h7l2 2h9v12Z" />
    <path v-else-if="name === 'folder-open'" d="M3 19V5h7l2 2h8v4M3 19l3-8h16l-3 8Z" />
    <path v-else-if="name === 'archive'" d="M3 4h18v5H3ZM5 9v11h14V9m-9 4h4" />
    <path v-else-if="name === 'image'" d="M3 4h18v16H3ZM3 17l5-5 4 4 3-3 6 5M16 8h.01" />
    <g v-else-if="name === 'file' || name === 'file-text'">
      <path d="M5 3h9l5 5v13H5ZM14 3v5h5" />
      <path v-if="name === 'file-text'" d="M8 12h8m-8 4h8" />
    </g>
    <path v-else-if="name === 'pin'" d="M12 16v5M8 3h8l-1 2v5l3 4v2H6v-2l3-4V5Z" transform="rotate(45 12 12)" :fill="solid ? 'currentColor' : 'none'" />
    <g v-else-if="name === 'search'"><circle cx="10.5" cy="10.5" r="5.5"/><path d="m15 15 5 5"/></g>
    <path v-else-if="name === 'moon'" d="M20 15A9 9 0 0 1 9 4a9 9 0 1 0 11 11Z" />
    <g v-else-if="name === 'sun'"><circle cx="12" cy="12" r="4"/><path d="M12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.5 1.5m11 11L19 19M5 19l1.5-1.5m11-11L19 5"/></g>
    <g v-else-if="name === 'settings'"><path d="m10 3-.6 2.4-2 .9-2.2-.9-2 3.4L5 10.5v3l-1.8 1.7 2 3.4 2.2-.9 2 .9.6 2.4h4l.6-2.4 2-.9 2.2.9 2-3.4L19 13.5v-3l1.8-1.7-2-3.4-2.2.9-2-.9L14 3Z"/><circle cx="12" cy="12" r="3"/></g>
    <path v-else-if="name === 'send'" d="m5 3 15 9-15 9 3-9Z" fill="currentColor" />
    <rect v-else-if="name === 'stop'" x="5" y="5" width="14" height="14" fill="currentColor" />
    <path v-else-if="name === 'menu'" d="M4 6h16M4 12h16M4 18h16" />
    <g v-else-if="name === 'tree'"><path d="M6 6v8a4 4 0 0 0 4 4h4M6 12h8"/><circle cx="17" cy="12" r="2"/><circle cx="17" cy="18" r="2"/></g>
    <path v-else-if="name === 'down'" d="m6 9 6 6 6-6" />
  </svg>
</template>
