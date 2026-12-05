<script>
import DOMPurify from 'dompurify'
import markdown from './message-markdown.js'

let graphviz
let mermaid
let nextId = 0
let plantumlQueue = Promise.resolve()

async function renderDiagram({ language, source }, signal) {
  if (language === 'plantuml') {
    const image = plantumlQueue.then(async () => {
      if (signal.aborted) throw new Error()
      const response = await fetch('/api/diagrams/plantuml', {
        method: 'POST',
        headers: { 'Content-Type': 'application/json', 'X-AckChat': '1' },
        body: JSON.stringify({ source }),
        signal,
      })
      if (!response.ok || response.headers.get('Content-Type') !== 'image/png') throw new Error()
      return response.blob()
    })
    plantumlQueue = image.then(() => {}, () => {})
    return image
  }
  let svg
  if (language === 'graphviz') {
    graphviz ??= import('@viz-js/viz').then(({ instance }) => instance())
    svg = (await graphviz).renderString(source, { format: 'svg' })
  } else {
    mermaid ??= import('mermaid').then(({ default: engine }) => {
      engine.initialize({
        startOnLoad: false,
        securityLevel: 'strict',
        suppressErrorRendering: true,
        htmlLabels: false,
        secure: ['secure', 'securityLevel', 'startOnLoad', 'suppressErrorRendering', 'maxTextSize', 'maxEdges', 'htmlLabels', 'themeCSS', 'themeVariables', 'fontFamily', 'altFontFamily'],
      })
      return engine
    })
    const engine = await mermaid
    if (signal.aborted) throw new Error()
    svg = (await engine.render(`ackchat-diagram-${++nextId}`, source)).svg
    // Mermaid's responsive SVG uses percentage sizing; give the image intrinsic dimensions.
    const element = new DOMParser().parseFromString(svg, 'image/svg+xml').documentElement
    if (element instanceof SVGSVGElement) {
      const { width, height } = element.viewBox.baseVal
      for (const [axis, size] of Object.entries({ width, height })) {
        const length = element.getAttribute(axis)
        if (size > 0 && (!length || length.endsWith('%'))) element.setAttribute(axis, size)
      }
      svg = element.outerHTML
    }
  }
  return new Blob([svg], { type: 'image/svg+xml' })
}
</script>

<script setup>
import { computed, nextTick, onBeforeUnmount, ref, watch, watchEffect } from 'vue'

const props = defineProps({ text: String, running: Boolean })
const root = ref(null)
const mathMenu = ref(null)
const copyButton = ref(null)
const copyStatus = ref('')
let activeFormula
let statusTimer
const rendered = computed(() => {
  const diagrams = props.running ? null : []
  const formulas = []
  const html = DOMPurify.sanitize(markdown.render(props.text ?? '', { diagrams, formulas }), {
    // KaTeX stores the TeX source in MathML annotations. Drop their text too.
    FORBID_TAGS: ['annotation'],
    ADD_FORBID_CONTENTS: ['annotation'],
  })
  return { html, diagrams, formulas }
})

function closeMathMenu() {
  clearTimeout(statusTimer)
  activeFormula = null
  mathMenu.value?.hidePopover()
}

async function openMathMenu(event) {
  const formula = event.target.closest('[data-math]')
  if (!formula || !root.value.contains(formula)) return
  const source = rendered.value.formulas[Number(formula.dataset.math)]
  if (source === undefined) return
  event.preventDefault()
  closeMathMenu()
  const selection = { source }
  activeFormula = selection
  copyStatus.value = ''
  const rect = formula.getBoundingClientRect()
  const fromKeyboard = event.clientX === 0 && event.clientY === 0
  await nextTick()
  if (activeFormula !== selection) return
  const menu = mathMenu.value
  menu.showPopover()
  const x = fromKeyboard ? rect.left : event.clientX
  const y = fromKeyboard ? rect.bottom : event.clientY
  menu.style.left = `${Math.max(0, Math.min(x, innerWidth - menu.offsetWidth))}px`
  menu.style.top = `${Math.max(0, Math.min(y, innerHeight - menu.offsetHeight))}px`
  copyButton.value.focus({ preventScroll: true })
}

async function copyMath() {
  const formula = activeFormula
  if (!formula) return
  let copied = false
  try {
    if (navigator.clipboard) {
      await navigator.clipboard.writeText(formula.source)
      copied = true
    }
  } catch {
    // The selection-based fallback also works on self-hosted HTTP.
  }
  if (activeFormula !== formula || !mathMenu.value?.matches(':popover-open')) return
  if (!copied) {
    const field = document.createElement('textarea')
    field.value = formula.source
    field.readOnly = true
    field.style.cssText = 'position: absolute; inset: 0; opacity: 0; pointer-events: none;'
    mathMenu.value.append(field)
    try {
      field.select()
      copied = document.execCommand('copy')
    } catch {
      copied = false
    } finally {
      field.remove()
      copyButton.value.focus({ preventScroll: true })
    }
  }
  copyStatus.value = copied ? 'コピーしました' : 'コピーできませんでした'
  clearTimeout(statusTimer)
  statusTimer = setTimeout(closeMathMenu, 1500)
}

watch(rendered, closeMathMenu)
onBeforeUnmount(closeMathMenu)

watchEffect(cleanup => {
  const element = root.value
  const { diagrams } = rendered.value
  if (!element || !diagrams?.length) return
  const controller = new AbortController()
  const urls = []
  cleanup(() => {
    controller.abort()
    urls.forEach(url => URL.revokeObjectURL(url))
  })
  for (const target of element.querySelectorAll('[data-diagram]')) {
    const diagram = diagrams[Number(target.dataset.diagram)]
    renderDiagram(diagram, controller.signal).then(blob => {
      if (controller.signal.aborted) return
      const image = document.createElement('img')
      image.alt = `${diagram.language} 図`
      image.src = URL.createObjectURL(blob)
      urls.push(image.src)
      target.replaceChildren(image)
    }).catch(() => {
      if (controller.signal.aborted) return
      const notice = document.createElement('small')
      notice.textContent = `${diagram.language} の図を描画できませんでした`
      target.prepend(notice)
    })
  }
}, { flush: 'post' })
</script>

<template>
  <div ref="root" class="message-markdown" @contextmenu="openMathMenu" v-html="rendered.html"></div>
  <div ref="mathMenu" class="math-menu" popover>
    <button ref="copyButton" type="button" v-show="!copyStatus" @click="copyMath">コードをコピー</button>
    <div v-show="copyStatus" class="math-copy-status" role="status">{{ copyStatus }}</div>
  </div>
</template>
