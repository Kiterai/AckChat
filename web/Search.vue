<script setup>
import { ref, watch } from 'vue'
import { api } from './api'

defineEmits(['select'])
const query = ref('')
const mode = ref('exact')
const hits = ref([])
const loading = ref(false)
const error = ref('')

watch([query, mode], ([q, value], _, cleanup) => {
  hits.value = []
  error.value = ''
  loading.value = Boolean(q)
  if (!q) return
  const controller = new AbortController()
  const timer = setTimeout(async () => {
    try {
      const results = await api(`/search?${new URLSearchParams({ q, mode: value })}`, 'GET', undefined, controller.signal)
      if (!controller.signal.aborted) hits.value = results
    } catch (failure) {
      if (!controller.signal.aborted) error.value = failure.message
    } finally {
      if (!controller.signal.aborted) loading.value = false
    }
  }, 200)
  cleanup(() => {
    clearTimeout(timer)
    controller.abort()
  })
})
</script>

<template>
  <div class="search-modes">
    <label><input v-model="mode" type="radio" value="exact"> 完全一致</label>
    <label><input v-model="mode" type="radio" value="fuzzy"> あいまい</label>
    <label><input v-model="mode" type="radio" value="vector"> ベクトル</label>
  </div>
  <textarea v-model="query" autofocus rows="1" maxlength="256" placeholder="検索..." aria-label="検索文字列"></textarea>
  <div v-if="loading" class="spinner" role="status" aria-label="検索中"></div>
  <p v-else-if="error" class="error">{{ error }}</p>
  <p v-else-if="query && !hits.length" class="muted">一致するメッセージはありません。</p>
  <button v-for="hit in hits" :key="`${hit.id}-${hit.role}`" class="search-hit" @click="$emit('select', hit)">
    <span class="muted">{{ hit.title }} · {{ hit.role === 'user' ? 'ユーザ' : 'エージェント' }}</span>
    <span class="snippet"><template v-for="(part, index) in hit.parts" :key="index"><strong v-if="part.matched">{{ part.text }}</strong><template v-else>{{ part.text }}</template></template></span>
  </button>
</template>
