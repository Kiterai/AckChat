import { tex } from '@mdit/plugin-tex'
import hljs from 'highlight.js/lib/core'
import bash from 'highlight.js/lib/languages/bash'
import css from 'highlight.js/lib/languages/css'
import javascript from 'highlight.js/lib/languages/javascript'
import json from 'highlight.js/lib/languages/json'
import python from 'highlight.js/lib/languages/python'
import rust from 'highlight.js/lib/languages/rust'
import sql from 'highlight.js/lib/languages/sql'
import typescript from 'highlight.js/lib/languages/typescript'
import xml from 'highlight.js/lib/languages/xml'
import katex from 'katex'
import MarkdownIt from 'markdown-it'

for (const [name, grammar] of Object.entries({ bash, css, javascript, json, python, rust, sql, typescript, xml })) {
  hljs.registerLanguage(name, grammar)
}

const markdown = new MarkdownIt({
  html: false,
  linkify: true,
  highlight: (code, language) => {
    // Use escaped plain code for unknown languages and large snippets.
    if (!language || !hljs.getLanguage(language) || code.length > 16000) return ''
    return hljs.highlight(code, { language, ignoreIllegals: true }).value
  },
}).use(tex, {
  render: (source, displayMode) => {
    const math = katex.renderToString(source, {
      displayMode,
      output: 'mathml',
      throwOnError: false,
      trust: false,
      maxExpand: 1000,
      maxSize: 20,
    })
    return displayMode ? `<div class="math-block">${math}</div>\n` : math
  },
})

function splitDefinition(line, env) {
  if (!/[ \t]:[ \t]/.test(line)) return null
  const inline = new markdown.inline.State(line, markdown, env, [])
  while (inline.pos < inline.posMax) {
    const pos = inline.pos
    if (line[pos] === ':' && /[ \t]:[ \t]/.test(line.slice(pos - 1, pos + 2))) {
      const term = line.slice(0, pos).trim()
      const description = line.slice(pos + 1).trim()
      return term && description ? [term, description] : null
    }
    // Skip inline constructs such as code spans and links when looking for the separator.
    markdown.inline.skipToken(inline)
  }
  return null
}

markdown.core.ruler.before('inline', 'definition_list', state => {
  const tokens = []
  for (let index = 0; index < state.tokens.length; index++) {
    const token = state.tokens[index]
    if (token.type !== 'paragraph_open') {
      tokens.push(token)
      continue
    }
    const definitions = state.tokens[index + 1].content.split('\n').map(line => splitDefinition(line, state.env))
    if (!definitions.every(Boolean)) {
      tokens.push(token)
      continue
    }
    tokens.push(new state.Token('dl_open', 'dl', 1))
    for (const [term, description] of definitions) {
      for (const [tag, content] of [['dt', term], ['dd', description]]) {
        const inline = new state.Token('inline', '', 0)
        inline.content = content
        inline.children = []
        tokens.push(new state.Token(`${tag}_open`, tag, 1), inline, new state.Token(`${tag}_close`, tag, -1))
      }
    }
    tokens.push(new state.Token('dl_close', 'dl', -1))
    index += 2
  }
  state.tokens = tokens
})

const renderFence = markdown.renderer.rules.fence
const diagramLanguages = new Set(['graphviz', 'mermaid', 'plantuml'])

markdown.renderer.rules.fence = (tokens, index, options, env, renderer) => {
  const token = tokens[index]
  const language = markdown.utils.unescapeAll(token.info).trim().split(/\s+/, 1)[0]
  const code = renderFence(tokens, index, options, env, renderer)
  if (!language) return code
  const label = `<small class="code-language">${markdown.utils.escapeHtml(language)}</small>\n`
  const name = language.toLowerCase()
  if (!env.diagrams || !diagramLanguages.has(name) || token.content.length > 16000) return label + code
  const position = env.diagrams.push({ language: name, source: token.content }) - 1
  return `<div data-diagram="${position}">${label}${code}</div>\n`
}

markdown.renderer.rules.table_open = () => '<div class="markdown-table"><table>\n'
markdown.renderer.rules.table_close = () => '</table></div>\n'

export default markdown
