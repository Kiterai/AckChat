import assert from 'node:assert/strict'
import { test } from 'node:test'
import markdown from './message-markdown.js'

function mathModes(html) {
  return [...html.matchAll(/<math\b[^>]*>/g)]
    .map(([tag]) => tag.includes('display="block"') ? 'display' : 'inline')
}

test('inline formulas allow padding and adjacent prose', () => {
  const html = markdown.render(String.raw`A$ x_i^2 $B、$\frac{1}{\sqrt{x}}$ と $\text{\$5}$`)
  assert.deepEqual(mathModes(html), ['inline', 'inline', 'inline'])
  assert.match(html, /<msubsup>/)
  assert.match(html, /<mfrac>/)
  assert.match(html, /<msqrt>/)
  assert.match(html, /<mtext>\$5<\/mtext>/)
})

test('display formulas work in prose and do not consume the next block', () => {
  const html = markdown.render('前 $$x^2$$ 後\n\n$$\na=b+c\n$$。\n\n$$\ny^2\n$$')
  assert.deepEqual(mathModes(html), ['display', 'display', 'display'])
  assert.match(html, /前 <span class="math-block">.*<\/span> 後/)
  assert.match(html, /。\s*<span class="math-block">/)
})

test('formulas keep the TeX source separately from rendered markup', () => {
  const formulas = []
  const html = markdown.render('前 $ x_i $ 後\n\n$$\na=b+c\n$$', { formulas })
  assert.deepEqual(formulas, [' x_i ', '\na=b+c\n'])
  assert.match(html, /<span class="math-inline" data-math="0" tabindex="0">/)
  assert.match(html, /<span class="math-block" data-math="1" tabindex="0">/)
})

test('math colons do not split definitions, including across soft line breaks', () => {
  const html = markdown.render('$a : b\nc : d$\n\n$a : b$ : 比\n値 : $x$')
  assert.deepEqual(mathModes(html), ['inline', 'inline', 'inline'])
  assert.match(html, /^<p>[\s\S]+?<\/p>\n<dl><dt>/)
  assert.match(html, /<\/dt><dd>比<\/dd><dt>値<\/dt>/)
})

test('code, escaped dollars, prices, and unclosed display delimiters stay literal', () => {
  const html = markdown.render('`$x$`、\\$5、$10 から $20。\n\n$$\n\n```tex\n$$\n```')
  assert.deepEqual(mathModes(html), [])
  assert.match(html, /<code>\$x\$<\/code>、\$5、\$10 から \$20。/)
  assert.match(html, /<p>\$\$<\/p>/)
  assert.match(html, /<pre><code class="language-tex">\$\$\n<\/code><\/pre>/)
})
