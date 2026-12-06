import assert from 'node:assert/strict'
import { once } from 'node:events'
import { createServer, get } from 'node:http'
import { setTimeout as delay } from 'node:timers/promises'

const origin = 'http://app:8080'
const model = 'sandbox-verification'
const report = '成果物.txt'
const png = 'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+/mioAAAAASUVORK5CYII='
const pdfHeader = Buffer.from('%PDF-1.7\n').toString('base64')
const code = [
  'from pathlib import Path',
  'from base64 import b64decode',
  'from os import statvfs',
  'from json import dumps',
  `Path(${JSON.stringify(report)}).write_text('hello\\n', encoding='utf-8')`,
  `Path('pixel.png').write_bytes(b64decode('${png}'))`,
  `Path('document.pdf').write_bytes(b64decode('${pdfHeader}'))`,
  'mount = statvfs(".")',
  'limits = {"storage": mount.f_blocks * mount.f_frsize}',
  `limits["report_path"] = str(Path(${JSON.stringify(report)}).resolve())`,
  'cgroup = Path("/sys/fs/cgroup")',
  'for key in ("cpu.max", "memory.max", "memory.swap.max", "pids.max"):',
  '    if (cgroup / key).exists():',
  '        limits[key] = (cgroup / key).read_text().strip()',
  'print(dumps(limits))',
].join('\n')
const calls = ['python_run', 'file_read', 'file_edit', 'file_glob', 'file_grep', 'file_save']
const hold = Promise.withResolvers()
const firstContinuation = Promise.withResolvers()
let secondContinued = false
let cookie

async function request(path, { method = 'GET', body, status = 200 } = {}) {
  const response = await fetch(`${origin}${path}`, {
    method, signal: AbortSignal.timeout(120_000),
    headers: {
      'X-AckChat': '1',
      ...(cookie ? { Cookie: cookie } : {}),
      ...(body ? { 'Content-Type': 'application/json' } : {}),
    },
    body: JSON.stringify(body),
  })
  if (response.headers.has('set-cookie')) cookie = response.headers.get('set-cookie').split(';')[0]
  const text = await response.text()
  assert.equal(response.status, status, `${method} ${path}: ${text}`)
  return {
    headers: response.headers,
    body: response.headers.get('content-type')?.includes('application/json') ? JSON.parse(text) : text,
  }
}

async function until(check, description) {
  for (let attempt = 0; attempt < 180; attempt++) {
    const result = await check()
    if (result) return result
    await delay(500)
  }
  throw new Error(`Timed out: ${description}`)
}

async function docker(path) {
  return new Promise((resolve, reject) => {
    get({ socketPath: '/var/run/docker.sock', path, signal: AbortSignal.timeout(5000) }, async response => {
      try {
        assert.equal(response.statusCode, 200, path)
        resolve(JSON.parse(Buffer.concat(await Array.fromAsync(response)).toString()))
      } catch (error) {
        reject(error)
      }
    }).on('error', reject)
  })
}

const containers = turn => docker(`/containers/json?${new URLSearchParams({
  all: '1', filters: JSON.stringify({ name: [`^/ackchat-${turn.turn_id}-`] }),
})}`)

const tool = (name, args, call_id = name) => ({
  type: 'function_call', name, call_id, arguments: JSON.stringify(args),
})

async function provider(req, res) {
  if (req.url === '/embed') {
    const body = JSON.parse(Buffer.concat(await Array.fromAsync(req)).toString())
    return res.writeHead(200, { 'Content-Type': 'application/json' })
      .end(JSON.stringify(body.inputs.map(() => [1, ...Array(383).fill(0)])))
  }
  if (req.url === '/v1/models') {
    return res.writeHead(200, { 'Content-Type': 'application/json' })
      .end(JSON.stringify({ data: [{ id: model }] }))
  }
  assert.equal(req.url, '/v1/responses')
  const body = JSON.parse(Buffer.concat(await Array.fromAsync(req)).toString())
  const send = (output, answer) => {
    res.writeHead(200, { 'Content-Type': 'text/event-stream' })
    if (answer) res.write(`data: ${JSON.stringify({ type: 'response.output_text.delta', delta: answer })}\n\n`)
    res.end(`data: ${JSON.stringify({ type: 'response.completed', response: { output } })}\n\n`)
  }
  if (body.max_output_tokens) return send([], 'Sandbox verification')
  const prompt = body.input[0].content
  const results = Object.fromEntries(body.input.filter(item => item.type === 'function_call_output')
    .map(item => [item.call_id, typeof item.output === 'string' ? JSON.parse(item.output) : item.output]))
  const offered = (body.tools ?? []).map(item => item.name)
  if (prompt === 'disabled') {
    assert.ok(!calls.some(name => offered.includes(name)))
    return send([], 'disabled')
  }
  assert.ok(calls.every(name => offered.includes(name)))
  if (prompt === 'first') {
    if (!results.python_run) return send([tool('python_run', { code })])
    assert.equal(results.python_run.exit_code, 0, JSON.stringify(results.python_run))
    const limits = JSON.parse(results.python_run.output)
    assert.ok(Math.abs(limits.storage - 2_000_000_000) < 4096)
    if ('cpu.max' in limits) {
      const [quota, period] = limits['cpu.max'].split(' ').map(Number)
      assert.ok(quota > 0)
      assert.equal(quota, period)
      assert.equal(limits['memory.max'], '512000000')
      assert.equal(limits['memory.swap.max'], '0')
      assert.equal(limits['pids.max'], '8')
    }
    if (!results.file_save) {
      return send([
        tool('file_edit', { action: 'replace', path: report, old: 'hello', text: 'saved' }),
        tool('file_read', { path: report }),
        tool('file_glob', { path: '**/*.txt' }),
        tool('file_grep', { path: report, pattern: '^saved$' }),
        tool('file_read', { path: 'pixel.png', format: 'image' }, 'image'),
        tool('file_read', { path: 'document.pdf', format: 'pdf' }, 'pdf'),
        tool('file_save', { path: limits.report_path }),
      ])
    }
    assert.match(results.file_edit.diff, /\+saved/)
    assert.deepEqual(results.file_read, { text: 'saved\n' })
    assert.deepEqual(results.file_glob.paths, [report])
    assert.deepEqual(results.file_grep.matches, [{ line: 1, text: 'saved' }])
    assert.equal(results.image[0].image_url, `data:image/png;base64,${png}`)
    assert.equal(results.pdf[0].file_data, `data:application/pdf;base64,${pdfHeader}`)
    assert.deepEqual(results.file_save, { name: report, size: 6, saved: true })
    firstContinuation.resolve()
    await hold.promise
    return send([], 'saved')
  }
  if (prompt === 'second') {
    if (!results.python_run) {
      return send([tool('python_run', { code: [
        'from pathlib import Path',
        'from base64 import b64decode',
        `print(Path(${JSON.stringify(report)}).exists())`,
        `Path('document.pdf').write_bytes(b64decode('${pdfHeader}'))`,
      ].join('\n') })])
    }
    assert.equal(results.python_run.output, 'False\n')
    if (!results.file_save) {
      return send([
        tool('file_save', { path: 'document.pdf' }),
        tool('file_save', { path: '/work/../work/document.pdf' }, 'outside_save'),
      ])
    }
    assert.deepEqual(results.file_save, { name: 'document.pdf', size: 9, saved: true })
    assert.match(results.outside_save.error, /inside the workspace/)
    secondContinued = true
    return send([], 'separate workspace')
  }
  if (prompt === 'stop') return send([tool('python_run', { code: 'import time; time.sleep(25)' })])
  assert.equal(prompt, 'failure')
  if (!results.python_run) return send([tool('python_run', { code: 'print("before failure")' })])
  assert.equal(results.python_run.output, 'before failure\n')
  res.writeHead(502).end()
}

const server = createServer((req, res) => {
  provider(req, res).catch(error => {
    console.error(error)
    process.exitCode = 1
    res.writeHead(500).end()
  })
})
server.listen(8090, '0.0.0.0')
await once(server, 'listening')

try {
  await until(async () => (await fetch(origin).catch(() => null))?.ok, 'AckChat startup')
  await request('/api/login', {
    method: 'POST', body: { email: 'verify@example.com', password: 'ackchat-compose-verification' },
  })
  await request('/api/connections', {
    method: 'POST', status: 201, body: { kind: 'responses', base: 'http://verify:8090/v1', key: 'verification-key' },
  })
  const definition = { name: '隔離環境の検証', backend: 'api', system_prompt: '' }
  await request('/api/agents', { method: 'POST', status: 201, body: definition })
  const { body: { agents: [agent], connections: [connection] } } = await request('/api/agents')
  assert.equal(agent.python_enabled, false)
  const submit = async prompt => (await request('/api/turns', {
    method: 'POST', body: {
      id: crypto.randomUUID(), prompt, agent_id: agent.id, connection_id: connection.id,
      model, effort: 'default', access: 'none',
    },
  })).body
  const getTurn = async turn => (await request(`/api/sessions/${turn.session_id}`)).body.turns
    .find(item => item.id === turn.turn_id)
  const watch = async turn => {
    const { body } = await request(`/api/turns/${turn.turn_id}/stream`)
    return [...body.matchAll(/^data: (.+)$/gm)].map(match => JSON.parse(match[1])).at(-1)
  }

  assert.equal((await watch(await submit('disabled'))).answer, 'disabled')
  await request(`/api/agents/${agent.id}`, {
    method: 'PATCH', status: 204, body: { ...definition, python_enabled: true },
  })
  const first = await submit('first')
  await Promise.race([
    firstContinuation.promise,
    watch(first).then(turn => assert.fail(`First response ended before its hold: ${JSON.stringify(turn)}`)),
    delay(100_000, null, { ref: false }).then(() => assert.fail('First response did not reach its hold')),
  ])
  const [active] = await containers(first)
  const { HostConfig: limits, Config: config } = await docker(`/containers/${active.Id}/json`)
  assert.equal(limits.NanoCpus, 1_000_000_000)
  assert.equal(limits.Memory, 512_000_000)
  assert.equal(limits.MemorySwap, limits.Memory)
  assert.equal(limits.PidsLimit, 8)
  assert.match(limits.Tmpfs['/work'], /(?:^|,)size=2000000000(?:,|$)/)
  assert.equal(limits.NetworkMode, 'none')
  assert.equal(limits.ReadonlyRootfs, true)
  assert.equal(config.User, '65534:65534')
  assert.deepEqual(limits.Binds ?? [], [])
  console.log('Container resource limits and isolation settings passed')

  const second = await submit('second')
  await until(async () => (await getTurn(second)).tool_calls.some(call => call.label === 'Python実行'), 'queued tool')
  await delay(750)
  assert.equal((await containers(second)).length, 0)
  assert.equal(secondContinued, false)
  hold.resolve()
  const [completed, completedSecond] = await Promise.all([watch(first), watch(second)])
  assert.equal(completed.state, 'done')
  assert.equal(completedSecond.answer, 'separate workspace')
  assert.equal(completed.tool_calls[0].expansion, code)
  assert.match(completed.tool_calls.find(call => call.label === 'ファイル編集 replace').expansion, /\+saved/)
  assert.equal((await containers(first)).length, 0)
  assert.equal((await containers(second)).length, 0)
  assert.equal(completed.files.length, 1)
  assert.equal(completedSecond.files.length, 1)
  const [file] = completed.files
  const [relativeFile] = completedSecond.files
  assert.deepEqual((await getTurn(first)).files, completed.files)
  assert.equal(file.name, report)
  assert.equal(file.size, 6)
  const download = await request(`/api/files/${file.id}`)
  assert.equal(download.body, 'saved\n')
  assert.match(download.headers.get('content-disposition'), /attachment; filename\*=UTF-8''/)
  assert.equal(relativeFile.name, 'document.pdf')
  assert.equal((await request(`/api/files/${relativeFile.id}`)).body, '%PDF-1.7\n')
  console.log('Queue, workspace separation, summaries and artifact download passed')

  const stopping = await submit('stop')
  await until(async () => {
    const [running] = await containers(stopping)
    if (!running || running.State !== 'running') return false
    const top = await docker(`/containers/${running.Id}/top`)
    return top.Processes.some(row => row.at(-1).includes('time.sleep(25)'))
  }, 'Python subprocess')
  await request(`/api/turns/${stopping.turn_id}/stop`, { method: 'POST', status: 204 })
  assert.equal((await watch(stopping)).error, 'ユーザにより応答が停止されました')
  assert.equal((await containers(stopping)).length, 0)
  const failure = await submit('failure')
  assert.match((await watch(failure)).error, /HTTP 502/)
  assert.equal((await containers(failure)).length, 0)
  await request(`/api/sessions/${first.session_id}`, { method: 'DELETE', status: 204 })
  await request(`/api/files/${file.id}`, { status: 404 })
  console.log('Stop, provider failure, container cleanup and artifact deletion passed')
} finally {
  hold.resolve()
  server.closeAllConnections()
  server.close()
}
