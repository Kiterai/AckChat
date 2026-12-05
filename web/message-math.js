import katex from 'katex'

function dollarRunEnd(source, start, limit) {
  let end = start
  while (end < limit && source[end] === '$') end++
  return end
}

function nextDollar(source, start, limit) {
  for (let pos = start; pos < limit; pos++) {
    if (source[pos] === '$') return pos
    if (source[pos] === '\\') pos++
  }
  return -1
}

function inlineMath(state, silent) {
  const { src, pos, posMax } = state
  if (src[pos] !== '$') return false

  const start = dollarRunEnd(src, pos, posMax)
  const width = start - pos
  const close = width <= 2 ? nextDollar(src, start, posMax) : -1
  if (close !== -1) {
    const end = dollarRunEnd(src, close, posMax)
    const content = src.slice(start, close)
    // A single closing dollar before a digit is more likely another price.
    const beforeDigit = width === 1 && end < posMax && /[0-9]/.test(src[end])
    if (end - close === width && !beforeDigit && content.trim()) {
      if (!silent) state.push(width === 1 ? 'math_inline' : 'math_display', 'math', 0).content = content
      state.pos = end
      return true
    }
  }
  if (!silent) state.pending += src.slice(pos, start)
  state.pos = start
  return true
}

function displayMath(state, startLine, endLine, silent) {
  const { src, bMarks, tShift, eMarks, sCount, blkIndent } = state
  const open = bMarks[startLine] + tShift[startLine]
  const start = open + 2
  if (!src.startsWith('$$', open) || src[start] === '$') return false

  for (let line = startLine; line < endLine; line++) {
    const lineStart = line === startLine ? start : bMarks[line] + tShift[line]
    const lineEnd = eMarks[line]
    if (lineStart < lineEnd && sCount[line] < blkIndent) return false
    if (line > startLine && (src.startsWith('```', lineStart) || src.startsWith('~~~', lineStart))) return false
    const close = nextDollar(src, lineStart, lineEnd)
    if (close === -1) continue
    const end = dollarRunEnd(src, close, lineEnd)
    if (end - close !== 2) return false

    const trailing = src.slice(end, lineEnd).trim()
    // When both delimiters share a line with other content, let Markdown
    // parse the entire line inline (it may contain several display formulas).
    if (line === startLine && trailing) return false
    const content = line === startLine
      ? src.slice(start, close)
      : src.slice(start, eMarks[startLine]) + '\n'
        + state.getLines(startLine + 1, line, sCount[startLine], true)
        + src.slice(lineStart, close)
    if (!content.trim()) return false
    if (silent) return true

    state.line = line + 1
    const math = state.push('math_display', 'math', 0)
    math.content = content
    math.map = [startLine, state.line]
    if (trailing) {
      const inline = state.push('inline', '', 0)
      inline.content = trailing
      inline.children = []
    }
    return true
  }
  return false
}

function renderMath(token, displayMode, env) {
  const math = katex.renderToString(token.content, {
    displayMode,
    output: 'mathml',
    throwOnError: false,
    trust: false,
    maxExpand: 1000,
    maxSize: 20,
  })
  const target = env.formulas ? ` data-math="${env.formulas.push(token.content) - 1}" tabindex="0"` : ''
  const style = displayMode ? 'math-block' : 'math-inline'
  return `<span class="${style}"${target}>${math}</span>${token.block ? '\n' : ''}`
}

export default function messageMath(markdown) {
  markdown.inline.ruler.after('escape', 'math_inline', inlineMath)
  markdown.block.ruler.after('blockquote', 'math_display', displayMath, {
    alt: ['paragraph', 'reference', 'blockquote', 'list'],
  })
  markdown.renderer.rules.math_inline = (tokens, index, _, env) => renderMath(tokens[index], false, env)
  markdown.renderer.rules.math_display = (tokens, index, _, env) => renderMath(tokens[index], true, env)
}
