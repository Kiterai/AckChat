import assert from 'node:assert/strict'
import { once } from 'node:events'
import { createServer } from 'node:http'
import { setTimeout as delay } from 'node:timers/promises'

const origin = 'http://app:8080'
const email = 'verify@example.com'
const password = 'ackchat-compose-verification'
const apiKey = 'verification-key'
const firstPrompt = 'ｶﾞ ＡＢＣ１２３％ _\n1行目'
const branchPrompt = '別の分岐'
const summary = 'Compose での確認'
const responseText = '途中の回答 完了'
const stopPrompt = '応答を停止するリクエスト'
const stoppedText = '停止前の回答'
const fallbackPrompt = 'Chat Completions での応答を確認する'
const toolLimitsPrompt = 'ツールの同時実行数と複数ラウンドを確認する'
const toolHistoryPrompts = {
  call: '履歴に残すツールを実行',
  recent: '直近のTool Callを再現',
  old: '古いTool Callを一覧とIDで参照',
  sibling: '分岐外のTool Callを参照',
  permanent: '古いTool Callも再現',
  disabled: '参照ツールを無効にする',
}
let archivedRunId
const requests = []
const fallbackPaths = []
let modelRequests = 0
let cookie
let stoppedStream
let activeToolQueries = 0
let peakToolQueries = 0

async function request(path, { method = 'GET', body, status = 200, writeHeader = true } = {}) {
  const headers = {}
  if (writeHeader) headers['X-AckChat'] = '1'
  if (cookie) headers.Cookie = cookie
  if (body !== undefined) headers['Content-Type'] = 'application/json'
  const response = await fetch(`${origin}${path}`, {
    method, headers, body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(10000),
  })
  const content = await response.text()
  assert.equal(response.status, status, `${method} ${path}: ${content}`)
  if (response.headers.has('set-cookie')) {
    const setCookie = response.headers.get('set-cookie')
    assert.match(setCookie, /HttpOnly/)
    assert.match(setCookie, /SameSite=Strict/)
    cookie = setCookie.split(';')[0]
  }
  const payload = response.headers.get('content-type')?.includes('application/json') ? JSON.parse(content) : content
  return payload
}

async function awaitReady() {
  for (let attempt = 0; attempt < 40; attempt++) {
    const response = await fetch(origin, { signal: AbortSignal.timeout(1500) }).catch(() => null)
    if (response?.ok) {
      const html = await response.text()
      assert.match(html, /<title>AckChat<\/title>/)
      const script = html.match(/src="([^"]+\.js)"/)?.[1]
      assert.ok(script, 'the production Vue bundle is referenced')
      assert.ok((await fetch(`${origin}${script}`, { signal: AbortSignal.timeout(3000) })).ok)
      return
    }
    await delay(500)
  }
  throw new Error('AckChat did not become ready')
}

async function login() {
  await request('/api/library', { status: 401 })
  await request('/api/data/export', { status: 401 })
  await request('/api/login', { method: 'POST', body: { email, password }, status: 403, writeHeader: false })
  await request('/api/login', { method: 'POST', body: { email, password } })
}

async function verifyData() {
  const chatgpt = [{
    id: 'external-chatgpt',
    title: 'ChatGPTの検証',
    current_node: 'selected',
    padding: ' '.repeat(520 * 1024),
    mapping: {
      question: { message: { author: { role: 'user' }, content: { parts: ['取り込んだ質問'] } } },
      selected: { parent: 'question', message: { author: { role: 'assistant' }, content: { parts: ['選択中の回答'] } } },
      other: { parent: 'question', message: { author: { role: 'assistant' }, content: { parts: ['別の回答'] } } },
    },
  }]
  const claude = [{
    uuid: 'external-claude',
    name: 'Claudeの検証',
    chat_messages: [
      { uuid: 'question', sender: 'human', text: 'Claudeへの質問' },
      { uuid: 'new', parent_message_uuid: 'question', sender: 'assistant', text: 'Claudeの再生成',
        created_at: '2026-12-06T00:00:00Z' },
      { uuid: 'old', parent_message_uuid: 'question', sender: 'assistant',
        content: [{ type: 'text', text: 'Claudeの最初の回答' }], created_at: '2026-12-05T00:00:00Z' },
    ],
  }]
  const runImport = (source, body, status = 200) => request(`/api/data/import/${source}`, { method: 'POST', body, status })
  assert.deepEqual(await runImport('chatgpt', chatgpt), { imported: 1, duplicates: 0, unsupported: 0 })
  assert.deepEqual(await runImport('chatgpt', chatgpt), { imported: 0, duplicates: 1, unsupported: 0 })
  await runImport('claude', chatgpt, 400)
  assert.deepEqual(await runImport('claude', claude), { imported: 1, duplicates: 0, unsupported: 0 })
  const library = await request('/api/library')
  const chat = library.find(item => item.name === 'ChatGPTの検証')
  const cl = library.find(item => item.name === 'Claudeの検証')
  const exported = await request('/api/data/export')
  assert.equal(exported.format, 'ackchat')
  assert.equal(exported.account, undefined)
  assert.equal(exported.connections[0].secret, undefined)
  const history = await request(`/api/sessions/${chat.id}`)
  assert.deepEqual(history.turns.map(turn => [turn.parent_id, turn.prompt, turn.answer]), [
    [null, '取り込んだ質問', '別の回答'], [null, '取り込んだ質問', '選択中の回答'],
  ])
  const claudeTurns = exported.turns.filter(turn => turn.session_id === cl.id)
  assert.deepEqual(claudeTurns.map(turn => [turn.parent_id, turn.answer]), [
    [null, 'Claudeの最初の回答'], [null, 'Claudeの再生成'],
  ])
  assert.equal(Date.parse(claudeTurns[1].responded_at), Date.parse('2026-12-06'))
  assert.equal((await request(`/api/search?mode=exact&q=${encodeURIComponent('選択中の回答')}`))[0].session_id, chat.id)
  for (const item of [chat, cl]) await request(`/api/sessions/${item.id}`, { method: 'DELETE', status: 204 })
}

async function mockResponses(request, response) {
  if (request.url === '/embed') {
    assert.equal(request.method, 'POST')
    const body = JSON.parse(Buffer.concat(await Array.fromAsync(request)).toString('utf8'))
    const toolQuery = body.inputs[0].startsWith('query: 同時実行の確認 ')
    if (toolQuery) {
      activeToolQueries++
      peakToolQueries = Math.max(peakToolQueries, activeToolQueries)
      await delay(300)
      activeToolQueries--
    }
    const vectors = body.inputs.map(input => {
      if (toolQuery) assert.match(input, /^query: 同時実行の確認 \d+$/)
      else if (input.startsWith('query: ')) assert.equal(input, 'query: 会話の返答')
      else assert.match(input, /^passage: /)
      assert.notEqual(input, 'passage: 途中の回答')
      const vector = Array(384).fill(0)
      vector[input === 'query: 会話の返答' || input === `passage: ${responseText}` ? 0 : 1] = 1
      return vector
    })
    response.writeHead(200, { 'Content-Type': 'application/json' }).end(JSON.stringify(vectors))
    return
  }
  if (request.url === '/v1/models') {
    assert.equal(request.method, 'GET')
    if (request.headers.authorization !== `Bearer ${apiKey}`) {
      response.writeHead(401).end()
      return
    }
    modelRequests++
    response.writeHead(200, { 'Content-Type': 'application/json' })
      .end(JSON.stringify({ data: [{ id: 'verification-model', display_name: '検証用モデル' }, { id: 'gpt-5' }] }))
    return
  }
  assert.equal(request.method, 'POST')
  assert.equal(request.headers.authorization, `Bearer ${apiKey}`)
  const chunks = await Array.fromAsync(request)
  const body = JSON.parse(Buffer.concat(chunks).toString('utf8'))
  if (request.url === '/v1/chat/completions') {
    await mockCompletions(body, response)
    return
  }
  assert.equal(request.url, '/v1/responses')
  assert.equal(body.store, false)
  assert.equal(body.stream, true)
  requests.push(body)
  if (!body.max_output_tokens && body.input.some(message => message.content === toolLimitsPrompt)) {
    response.writeHead(404).end()
    return
  }
  if (body.input.some(message => message.content === fallbackPrompt)) {
    fallbackPaths.push('responses')
    response.writeHead(404).end()
    return
  }
  if (body.input.at(-1).content === '失敗するリクエスト') {
    response.writeHead(429).end()
    return
  }
  const send = event => response.write(`data: ${JSON.stringify(event)}\r\n\r\n`)
  response.writeHead(200, { 'Content-Type': 'text/event-stream' })
  const last = body.input.at(-1)
  if (last.content === stopPrompt && !body.max_output_tokens) {
    stoppedStream = once(response, 'close').then(() => !response.writableEnded)
    send({ type: 'response.output_text.delta', delta: stoppedText })
    const timer = setTimeout(() => response.end(), 8000)
    await stoppedStream
    clearTimeout(timer)
    return
  }
  if (last.role === 'user' && ['フォルダ内を参照', '全体を参照'].includes(last.content) && !body.max_output_tokens) {
    assert.ok(body.tools.some(tool => tool.name === 'search_conversation_history'))
    const item = {
      type: 'function_call', name: 'search_conversation_history', call_id: 'history',
      arguments: JSON.stringify({ query: '会話の返答', group_id: null }),
    }
    send({ type: 'response.output_item.done', output_index: 0, item })
    send({ type: 'response.completed', response: { output: [item] } })
    response.end()
    return
  }
  const call = (name, args = {}) => {
    const item = { type: 'function_call', name, call_id: `verify_${name}`, arguments: JSON.stringify(args) }
    send({ type: 'response.output_item.done', output_index: 0, item })
    send({ type: 'response.completed', response: { output: [item] } })
    response.end()
  }
  if (!body.max_output_tokens && last.role === 'user') {
    if (last.content === toolHistoryPrompts.call) return call('get_model_info')
    if (last.content === toolHistoryPrompts.old) return call('list_tool_runs', { tool_name: 'get_model_info', limit: 1 })
    if (last.content === toolHistoryPrompts.sibling) return call('read_tool_result', { run_id: archivedRunId })
  }
  if (last.call_id === 'verify_list_tool_runs') {
    const { runs } = JSON.parse(last.output)
    assert.equal(runs.length, 1)
    assert.equal(runs[0].name, 'get_model_info')
    assert.equal(runs[0].result_available, true)
    archivedRunId = runs[0].run_id
    return call('read_tool_result', { run_id: archivedRunId })
  }
  if (body.max_output_tokens) {
    send({ type: 'response.output_text.delta', delta: summary })
  } else {
    send({ type: 'response.output_text.delta', delta: '途中の回答' })
    await delay(900)
    send({ type: 'response.output_text.delta', delta: ' 完了' })
  }
  send({ type: 'response.completed' })
  response.end()
}

async function mockCompletions(body, response) {
  assert.equal(body.stream, true)
  assert.equal(body.model, 'verification-model')
  const send = (delta, finish_reason = null) => {
    response.write(`data: ${JSON.stringify({ choices: [{ index: 0, delta, finish_reason }] })}\r\n\r\n`)
  }
  if (body.messages.at(1).content === toolLimitsPrompt) {
    const results = body.messages.filter(message => message.role === 'tool')
    assert.deepEqual(results.map(message => message.tool_call_id), results.map((_, i) => `verify_call_${i}`))
    for (const [i, result] of results.entries()) {
      const output = JSON.parse(result.content)
      if (i < 9) assert.ok(Array.isArray(output.results))
      else assert.equal(output.model_id, body.model)
    }
    response.writeHead(200, { 'Content-Type': 'text/event-stream' })
    if (results.length < 17) {
      const calls = results.length === 0
        ? Array.from({ length: 9 }, (_, i) => ({
          index: i, id: `verify_call_${i}`,
          function: { name: 'search_conversation_history', arguments: JSON.stringify({ query: `同時実行の確認 ${i}` }) },
        }))
        : [{
          index: 0, id: `verify_call_${results.length}`,
          function: { name: 'get_model_info', arguments: '{}' },
        }]
      send({ tool_calls: calls }, 'tool_calls')
    } else {
      send({ content: '途中の回答' })
      await delay(900)
      send({ content: ' 完了' }, 'stop')
    }
    response.end('data: [DONE]\r\n\r\n')
    return
  }
  assert.equal(body.messages.at(1).content, fallbackPrompt)
  const extra_content = { google: { thought_signature: 'mock-signature' } }
  const last = body.messages.at(-1)
  const toolMessage = body.messages.at(-2)
  if (last.role === 'tool' && (
    toolMessage.reasoning_content !== 'モデル情報を確認する'
    || toolMessage.tool_calls?.[0]?.extra_content?.google?.thought_signature !== 'mock-signature'
  )) {
    response.writeHead(400, { 'Content-Type': 'application/json' })
      .end(JSON.stringify({ error: { message: 'Missing or incorrect tool continuation metadata' } }))
    return
  }
  response.writeHead(200, { 'Content-Type': 'text/event-stream' })
  if (body.max_completion_tokens) {
    assert.equal(last.role, 'user')
    fallbackPaths.push('title')
    send({ content: summary })
    send({}, 'stop')
  } else if (last.role === 'user') {
    assert.equal(body.messages[0].content, 'Compose の検証')
    assert.ok(body.tools.some(tool => tool.function?.name === 'get_model_info'))
    fallbackPaths.push('chat')
    send({ reasoning_content: 'モデル情報を' })
    send({ reasoning_content: '確認する' })
    send({ tool_calls: [{ id: 'call_model', type: 'function', function: { name: 'get_model_info', arguments: '{' }, extra_content }] })
    send({ tool_calls: [{ id: 'call_model', function: { arguments: '}' } }] })
    send({}, 'tool_calls')
  } else {
    assert.equal(last.role, 'tool')
    assert.equal(last.tool_call_id, 'call_model')
    assert.equal(JSON.parse(last.content).model_id, body.model)
    assert.deepEqual(toolMessage.tool_calls, [
      { type: 'function', id: 'call_model', function: { name: 'get_model_info', arguments: '{}' }, extra_content },
    ])
    fallbackPaths.push('continuation')
    send({ content: '途中の回答' })
    await delay(900)
    send({ content: ' 完了' })
    send({}, 'stop')
  }
  response.end('data: [DONE]\r\n\r\n')
}

async function submit(settings, prompt, session_id, parent_id, state = 'done', group_id, access = 'none') {
  const id = crypto.randomUUID()
  const body = {
    id, session_id, group_id, parent_id, prompt, agent_id: settings.agents[0].id,
    connection_id: settings.connections[0].id, model: 'verification-model', effort: 'default', access,
  }
  const first = await request('/api/turns', { method: 'POST', body })
  const retry = await request('/api/turns', { method: 'POST', body })
  assert.deepEqual(retry, first)
  const stream = await request(`/api/turns/${id}/stream`)
  const updates = [...stream.matchAll(/^data: (.+)$/gm)].map(match => JSON.parse(match[1]))
  const terminal = updates.at(-1)
  assert.equal(terminal.state, state)
  assert.ok(Number.isFinite(Date.parse(terminal.responded_at)))
  if (state === 'done') {
    assert.ok(updates.some(update => update.state === 'running' && update.answer === '途中の回答'))
    assert.equal(terminal.answer, responseText)
  } else {
    assert.match(terminal.error, /HTTP 429/)
  }
  return first
}

async function libraryWithSummary(id) {
  for (let attempt = 0; attempt < 20; attempt++) {
    const library = await request('/api/library')
    if (library.some(item => item.id === id && !item.title_pending && item.name === summary)) return library
    await delay(250)
  }
  throw new Error('the generated title did not replace the fallback')
}

async function verifyToolHistory(settings) {
  const agent = settings.agents[0]
  const configure = settings => request(`/api/agents/${agent.id}`, {
    method: 'PATCH', status: 204, body: { ...agent, ...settings },
  })
  const input = prompt => requests.findLast(body => body.input.at(-1).content === prompt && !body.max_output_tokens).input
  const output = name => requests.findLast(body => body.input.at(-1).call_id === `verify_${name}`).input.at(-1)
  const root = await submit(settings, 'Tool Callの検証', null, null)
  const first = await submit(settings, toolHistoryPrompts.call, root.session_id, root.turn_id)
  const original = output('get_model_info')

  await configure({ tool_context_turns: 1 })
  const recent = await submit(settings, toolHistoryPrompts.recent, root.session_id, first.turn_id)
  assert.deepEqual(input(toolHistoryPrompts.recent).slice(0, 5), [
    ...input(toolHistoryPrompts.call),
    { type: 'function_call', name: 'get_model_info', call_id: 'verify_get_model_info', arguments: '{}' },
    original,
  ])
  await submit(settings, toolHistoryPrompts.old, root.session_id, recent.turn_id)
  const old = input(toolHistoryPrompts.old)
  assert.ok(!old.some(item => item.type === 'function_call_output'))
  assert.ok(old.some(item => item.role === 'assistant' && item.content.includes(archivedRunId)))
  assert.equal(output('read_tool_result').output, original.output)

  await submit(settings, toolHistoryPrompts.sibling, root.session_id, root.turn_id)
  assert.match(JSON.parse(output('read_tool_result').output).error, /not found on this conversation branch/)
  await configure({ tool_context_turns: 0, tool_context_permanent: true })
  await submit(settings, toolHistoryPrompts.permanent, root.session_id, recent.turn_id)
  assert.ok(input(toolHistoryPrompts.permanent).some(item => item.output === original.output))

  await configure({ tool_history_enabled: false })
  await submit(settings, toolHistoryPrompts.disabled, root.session_id, first.turn_id)
  const disabled = requests.findLast(body => body.input.at(-1).content === toolHistoryPrompts.disabled)
  assert.ok(!disabled.tools.some(tool => ['list_tool_runs', 'read_tool_result'].includes(tool.name)))
  await configure({})
  await request(`/api/sessions/${root.session_id}`, { method: 'DELETE', status: 204 })
}

async function verifyStop(settings) {
  const id = crypto.randomUUID()
  const { session_id } = await request('/api/turns', {
    method: 'POST', body: {
      id, prompt: stopPrompt, agent_id: settings.agents[0].id,
      connection_id: settings.connections[0].id, model: 'verification-model', effort: 'default', access: 'none',
    },
  })
  const history = async () => (await request(`/api/sessions/${session_id}`)).turns[0]
  let turn
  for (let attempt = 0; attempt < 40; attempt++) {
    turn = await history()
    if (turn.answer === stoppedText) break
    await delay(50)
  }
  assert.equal(turn.state, 'running')
  assert.equal(turn.answer, stoppedText)

  const stop = options => request(`/api/turns/${id}/stop`, { method: 'POST', status: 204, ...options })
  await stop({ writeHeader: false, status: 403 })
  await stop()
  assert.equal(await Promise.race([stoppedStream, delay(2000, false, { ref: false })]), true)
  const stream = await request(`/api/turns/${id}/stream`)
  const terminal = JSON.parse([...stream.matchAll(/^data: (.+)$/gm)].at(-1)[1])
  assert.equal(terminal.state, 'error')
  assert.equal(terminal.answer, stoppedText)
  assert.equal(terminal.error, 'ユーザにより応答が停止されました')
  assert.ok(Number.isFinite(Date.parse(terminal.responded_at)))
  await stop()
  assert.equal((await history()).error, terminal.error)
  await submit(settings, '停止後の続き', session_id, id)
  await request(`/api/sessions/${session_id}`, { method: 'DELETE', status: 204 })
}

async function verifyChat() {
  assert.deepEqual(await request('/api/library'), [], 'run against an empty verification project')
  const connection = { kind: 'responses', base: 'http://verify:8090/v1', key: apiKey }
  await request('/api/connections', {
    method: 'POST', status: 502, body: { ...connection, key: 'invalid-key' },
  })
  assert.deepEqual((await request('/api/agents')).connections, [])
  await request('/api/connections', {
    method: 'POST', status: 201, body: connection,
  })
  await request('/api/agents', {
    method: 'POST', status: 201, body: { name: '応答時の定義', backend: 'api', system_prompt: 'Compose の検証', model_info: true },
  })
  await request('/api/groups', { method: 'POST', status: 400, body: { name: '   ' } })
  await request('/api/groups', { method: 'POST', status: 201, body: { name: '最初のフォルダ' } })
  const [folder] = await request('/api/library')
  assert.equal(folder.name, '最初のフォルダ')
  await request('/api/groups', { method: 'POST', status: 201, body: { name: '次のフォルダ' } })
  const [newFolder, previousFolder] = await request('/api/library')
  assert.equal(newFolder.name, '次のフォルダ')
  assert.equal(previousFolder.id, folder.id)
  const pin = (id, pinned) => request('/api/pin', { method: 'POST', status: 204, body: { id, pinned } })
  await pin(folder.id, true)
  assert.equal((await request('/api/library'))[0].id, folder.id)
  await pin(folder.id, false)
  assert.equal((await request('/api/library'))[0].id, folder.id)
  const settings = await request('/api/agents')
  assert.equal(settings.connections[0].secret, undefined)
  assert.deepEqual(settings.connections[0].models, ['verification-model', 'gpt-5'])
  assert.deepEqual(settings.connections[0].model_names, { 'verification-model': 'verification-model', 'gpt-5': 'gpt-5' })
  assert.deepEqual(settings.connections[0].model_efforts, {})
  await request('/api/turns', {
    method: 'POST', status: 400,
    body: {
      id: crypto.randomUUID(), prompt: firstPrompt, agent_id: settings.agents[0].id,
      connection_id: settings.connections[0].id, model: 'gpt-5', effort: 'high', access: 'none',
    },
  })
  const first = await submit(settings, firstPrompt, null, null, 'done', folder.id)
  assert.equal(requests.filter(body => !body.max_output_tokens).length, 1)
  assert.ok(!requests[0].tools?.some(tool => tool.name === 'search_conversation_history'))
  const library = await libraryWithSummary(first.session_id)
  assert.equal(library.find(item => item.id === first.session_id).group_id, folder.id)
  await pin(first.session_id, true)
  assert.equal((await request('/api/library')).find(item => item.id === first.session_id).pinned, true)
  await request('/api/order', {
    method: 'POST', status: 204, body: { id: first.session_id, group_id: null, before: null },
  })
  const moved = (await request('/api/library')).find(item => item.id === first.session_id)
  assert.equal(moved.group_id, null)
  assert.equal(moved.pinned, false)
  await pin(first.session_id, true)
  assert.equal((await request('/api/library'))[0].id, first.session_id)
  await pin(first.session_id, false)
  assert.equal((await request('/api/library'))[0].id, first.session_id)
  await request('/api/order', {
    method: 'POST', status: 204, body: { id: first.session_id, group_id: folder.id, before: null },
  })
  await request(`/api/groups/${newFolder.id}`, { method: 'DELETE', status: 204 })
  const second = await submit(settings, '元の続き', first.session_id, first.turn_id)
  const fork = await submit(settings, branchPrompt, first.session_id, first.turn_id)
  assert.deepEqual(requests.at(-1).input.map(message => message.content), [firstPrompt, responseText, branchPrompt])
  const failed = await submit(settings, '失敗するリクエスト', first.session_id, fork.turn_id, 'error')
  const history = await request(`/api/sessions/${first.session_id}`)
  assert.deepEqual(history.turns.map(turn => [turn.id, turn.parent_id]), [
    [first.turn_id, null], [second.turn_id, first.turn_id], [fork.turn_id, first.turn_id], [failed.turn_id, fork.turn_id],
  ])
  assert.equal(history.turns[0].model_display_name, 'verification-model')
  assert.equal(history.turns[0].access, 'none')
  assert.ok(Number.isFinite(Date.parse(history.turns[0].responded_at)))
  for (const path of [
    `/chat/${first.session_id}`, `/chat/${first.session_id}/${first.turn_id}`,
    '/settings', '/settings/agents', '/settings/model-provider', '/settings/cli-agents', '/settings/data', '/settings/account',
  ]) {
    assert.match(await request(path), /<title>AckChat<\/title>/)
  }
  const search = (q, mode = 'fuzzy') => request(`/api/search?${new URLSearchParams({ q, mode })}`)
  assert.equal((await search('_\n1', 'exact'))[0].id, first.turn_id)
  const [hit] = await search('abc123%　が')
  assert.deepEqual(hit.parts.filter(part => part.matched).map(part => part.text), ['ｶﾞ', 'ＡＢＣ１２３％'])
  assert.equal((await search('途中の回答 別の分岐')).length, 0)
  // History is indexed asynchronously; all four prompts and three completed answers become searchable.
  let vectorHits = []
  for (let attempt = 0; attempt < 60; attempt++) {
    vectorHits = await search('会話の返答', 'vector')
    if (vectorHits.length === 7) break
    await delay(500)
  }
  assert.equal(vectorHits.length, 7)
  assert.deepEqual(vectorHits.slice(0, 3).map(hit => hit.role), ['assistant', 'assistant', 'assistant'])
  assert.equal(new Set(vectorHits.map(hit => `${hit.id}/${hit.role}`)).size, 7)
  assert.ok(vectorHits.every(hit => hit.parts.every(part => !part.matched)))
  const outside = await submit(settings, 'フォルダ外の会話', null, null)
  for (let attempt = 0; attempt < 60; attempt++) {
    vectorHits = await search('会話の返答', 'vector')
    if (vectorHits.some(hit => hit.session_id === outside.session_id && hit.role === 'assistant')) break
    await delay(500)
  }
  assert.ok(vectorHits.some(hit => hit.session_id === outside.session_id))
  const historySessions = () => {
    const call = requests.flatMap(body => body.input).findLast(item => item.type === 'function_call_output')
    return new Set(JSON.parse(call.output).results.map(hit => hit.session_id))
  }
  const groupSearch = await submit(settings, 'フォルダ内を参照', null, null, 'done', folder.id, 'group')
  assert.deepEqual(historySessions(), new Set([first.session_id]))
  const allSearch = await submit(settings, '全体を参照', null, null, 'done', null, 'all')
  const allSessions = historySessions()
  assert.ok(allSessions.has(first.session_id) && allSessions.has(outside.session_id))
  assert.ok(!allSessions.has(allSearch.session_id))
  for (const item of [outside, groupSearch, allSearch]) {
    await request(`/api/sessions/${item.session_id}`, { method: 'DELETE', status: 204 })
  }
  const fallback = await submit(settings, fallbackPrompt, null, null)
  await libraryWithSummary(fallback.session_id)
  assert.deepEqual(fallbackPaths, ['responses', 'chat', 'continuation', 'responses', 'title'])
  await request(`/api/sessions/${fallback.session_id}`, { method: 'DELETE', status: 204 })
  const toolLimits = await submit(settings, toolLimitsPrompt, null, null, 'done', null, 'all')
  assert.equal(peakToolQueries, 8, 'the ninth call waits for one of the eight running calls')
  await request(`/api/sessions/${toolLimits.session_id}`, { method: 'DELETE', status: 204 })
  await verifyToolHistory(settings)
  await verifyData()
  await verifyStop(settings)
  await request(`/api/agents/${settings.agents[0].id}`, {
    method: 'PATCH', status: 204, body: { name: '変更後の定義', backend: 'api', system_prompt: '' },
  })
  await request('/api/account', { method: 'PATCH', body: { email, password: `${password}-changed` } })
  await request('/api/logout', { method: 'POST' })
  await request('/api/library', { status: 401 })
  assert.equal(modelRequests, 1, 'settings and chat reuse the cached list')
}

async function verifyPersistence() {
  await request('/api/login', { method: 'POST', body: { email, password }, status: 401 })
  await request('/api/login', { method: 'POST', body: { email, password: `${password}-changed` } })
  const library = await request('/api/library')
  const session = library.find(item => !item.is_group)
  assert.equal(session.name, summary)
  const { turns } = await request(`/api/sessions/${session.id}`)
  assert.equal(turns.length, 4)
  assert.equal(turns[0].agent.name, '応答時の定義')
  const settings = await request('/api/agents')
  assert.equal(settings.agents[0].name, '変更後の定義')
  assert.equal(settings.connections[0].models[0], 'verification-model')
  assert.equal(settings.connections[0].model_names['verification-model'], 'verification-model')
  await submit(settings, '再起動後の確認', session.id, turns[1].id)
  assert.equal(modelRequests, 0, 'the unexpired cache survives an app restart')
  await request(`/api/groups/${session.group_id}`, { method: 'DELETE', status: 204 })
  assert.equal((await request('/api/library'))[0].group_id, null)
  await request(`/api/sessions/${session.id}`, { method: 'DELETE', status: 204 })
  assert.deepEqual(await request('/api/search?mode=fuzzy&q=abc123%25'), [])
  assert.deepEqual(await request(`/api/search?${new URLSearchParams({ mode: 'vector', q: '会話の返答' })}`), [])
}

const mock = createServer((request, response) => {
  mockResponses(request, response).catch(error => {
    console.error(error)
    response.destroy(error)
  })
})
mock.listen(8090, '0.0.0.0')
await once(mock, 'listening')
try {
  await awaitReady()
  if (process.argv[2] === 'persistence') {
    await verifyPersistence()
    console.log('PASS: credentials, connection key, history and branches after restart')
  } else {
    await login()
    await verifyChat()
    console.log('PASS: production bundle, login, streaming Responses API and Chat Completions fallback, retry, branching, search, data transfer and failure handling')
  }
} finally {
  mock.close()
}
