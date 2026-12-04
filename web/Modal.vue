<script setup>
import { onMounted, ref } from 'vue'

defineProps({ title: String })
defineEmits(['close'])
const dialog = ref(null)
onMounted(() => dialog.value.showModal())
</script>

<template>
  <dialog ref="dialog" @cancel.prevent="$emit('close')" @click.self="$emit('close')">
    <section class="dialog-body">
      <header class="bar">
        <h2>{{ title }}</h2>
        <button class="icon-button" aria-label="閉じる" @click="$emit('close')">×</button>
      </header>
      <slot />
    </section>
  </dialog>
</template>
