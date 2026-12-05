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
import { computed, ref, watchEffect } from 'vue'

const props = defineProps({ text: String, running: Boolean })
const root = ref(null)
const rendered = computed(() => {
  const diagrams = props.running ? null : []
  const html = DOMPurify.sanitize(markdown.render(props.text ?? '', { diagrams }), {
    // KaTeX stores the TeX source in MathML annotations. Drop their text too.
    FORBID_TAGS: ['annotation'],
    ADD_FORBID_CONTENTS: ['annotation'],
  })
  return { html, diagrams }
})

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
  <div ref="root" class="message-markdown" v-html="rendered.html"></div>
</template>
