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
import MarkdownIt from 'markdown-it'
import messageMath from './message-math.js'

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
}).use(messageMath)

function splitDefinitions(content, env) {
  if (!/[ \t]:[ \t]/.test(content)) return null
  const inline = new markdown.inline.State(content, markdown, env, [])
  const definitions = []
  let lineStart = 0
  let lineEnd = content.indexOf('\n')
  if (lineEnd === -1) lineEnd = content.length
  let separator = -1
  while (inline.pos < inline.posMax) {
    if (inline.pos < lineEnd) {
      const pos = inline.pos
      if (separator === -1 && content[pos] === ':' && /[ \t]:[ \t]/.test(content.slice(pos - 1, pos + 2))) {
        separator = pos
      }
      // Scan the whole paragraph so constructs spanning lines stay intact.
      markdown.inline.skipToken(inline)
      if (inline.pos > lineEnd) return null
      if (inline.pos < lineEnd) continue
    }
    if (separator === -1) return null
    const term = content.slice(lineStart, separator).trim()
    const description = content.slice(separator + 1, lineEnd).trim()
    if (!term || !description) return null
    definitions.push([term, description])
    separator = -1
    lineStart = inline.pos = lineEnd + 1
    lineEnd = content.indexOf('\n', lineStart)
    if (lineEnd === -1) lineEnd = content.length
  }
  return definitions
}

markdown.core.ruler.before('inline', 'definition_list', state => {
  const tokens = []
  for (let index = 0; index < state.tokens.length; index++) {
    const token = state.tokens[index]
    if (token.type !== 'paragraph_open') {
      tokens.push(token)
      continue
    }
    const definitions = splitDefinitions(state.tokens[index + 1].content, state.env)
    if (!definitions?.length) {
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
