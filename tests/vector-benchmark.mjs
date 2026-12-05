import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { readFileSync, readdirSync } from 'node:fs'
import { setTimeout as delay } from 'node:timers/promises'

const examples = [
  ['古い会話を後から読み返せるように自動保存したい', 'チャットの内容をアプリ終了後も残す設定は？'],
  ['海外出張の航空券を取り消したので払い戻しを申請する', '飛行機に乗らなくなったとき代金を返してもらうには'],
  ['子どもが誤って設定を変えないように画面をロックする', '幼児が操作しても端末の構成を変えられない方法'],
  ['PostgreSQLのWALをアーカイブして任意の時刻に復元する', 'データベースを障害発生直前の状態まで巻き戻したい'],
  ['図書館から借りた小説の返却期限を延長する', '貸し出し期間が終わる前に本をもう少し手元に置きたい'],
  ['サーバー証明書の有効期限を監視して更新漏れを防ぐ', 'HTTPSの期限切れが起きる前に通知を受け取りたい'],
  ['バッテリーの消耗を防ぐため休止中は無線通信を切る', '使っていない間の電池の減りを抑える設定'],
  ['ブラウザが記憶したログイン情報をまとめて削除する', 'ウェブサイトの保存済みパスワードを消したい'],
  ['資料の配色を変え、色覚の違いがあってもグラフを読みやすくする', '色の区別が難しい読者にも図表の内容が伝わる工夫'],
  ['保冷剤を入れた断熱バッグで生鮮食品を運ぶ', '暑い日に傷みやすい食材を冷たいまま持ち帰りたい'],
]
const distractors = [
  ['在庫', '商品の入出庫を記録した。棚卸しの担当者に件数を共有する。'],
  ['料理', '米を研いで三十分置く。吸水後に水を加えて強火にかける。'],
  ['天気', '午後から風が強まり、夜には雨の予報。洗濯物は昼までに取り込む。'],
  ['開発', 'コードレビューで変数名の修正を指摘した。次回のリリース前に対応する。'],
  ['移動', '電車の乗換案内を調べ、駅から会場までの徒歩経路を確認した。'],
  ['財務', '請求書に記載された振込先と支払期日を担当者が照合する。'],
  ['収納', '書類を年度ごとに箱に分け、不要になったものは処分する。'],
  ['写真', '画像の明るさと白色点のバランスを調整する。'],
  ['園芸', '鉢の土が乾いているので水を追加する。過剰な水やりは避ける。'],
  ['健康', '散歩の距離と歩いた時間を記録し、無理なく増やしていく。'],
]

const session = '6f31d20e-0315-40b0-afd1-2244be8e235d'
const timeout = 30_000
const app = 'http://app:8080'
const embeddings = 'http://embeddings/embed'
const sqlText = text => `'${text.replaceAll("'", "''")}'`
const sql = statement => execFileSync('psql', ['-XAtq', '-v', 'ON_ERROR_STOP=1'], {
  input: statement,
  encoding: 'utf8',
  timeout,
}).trim()

async function post(url, body, headers = {}) {
  const response = await fetch(url, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json', ...headers },
    body: JSON.stringify(body),
    signal: AbortSignal.timeout(timeout),
  })
  assert.ok(response.ok, `${url}: HTTP ${response.status} ${response.ok ? '' : await response.text()}`)
  return response
}

function timings(values) {
  const sorted = values.toSorted((a, b) => a - b)
  const percentile = p => Number(sorted[Math.ceil(sorted.length * p) - 1].toFixed(2))
  return { count: sorted.length, p50_ms: percentile(0.50), p95_ms: percentile(0.95) }
}

function verifyMigration() {
  const files = readdirSync('migrations').filter(file => file.endsWith('.sql')).sort()
  const migration = '0011_message_embeddings.sql'
  const previous = files.filter(file => file < migration).map(file => readFileSync(`migrations/${file}`, 'utf8'))
  const seed = `
    INSERT INTO sessions (id, name, position) VALUES ('${session}', '移行確認用', 0);
    INSERT INTO turns (id, session_id, prompt, answer, state, agent, connection_id, model, effort)
    VALUES
      (md5('finished')::uuid, '${session}', '保存済みの質問', '保存済みの回答',
       'done', '{}'::jsonb, '${session}', 'benchmark-fixture', 'default'),
      (md5('running')::uuid, '${session}', '実行中の質問', '途中の回答',
       'running', '{}'::jsonb, '${session}', 'benchmark-fixture', 'default');
  `
  const result = sql(`
    BEGIN;
    CREATE SCHEMA vector_migration_check;
    SET LOCAL search_path TO vector_migration_check, public;
    ${previous.join('\n')}
    ${seed}
    ${readFileSync(`migrations/${migration}`, 'utf8')}
    SELECT role FROM message_embedding_jobs ORDER BY turn_id = md5('running')::uuid, role;
    UPDATE turns SET state = 'error' WHERE id = md5('running')::uuid;
    SELECT role FROM message_embedding_jobs WHERE turn_id = md5('running')::uuid ORDER BY role;
    ROLLBACK;
  `)
  assert.deepEqual(result.split(/\r?\n/), ['assistant', 'user', 'user', 'assistant', 'user'])
  console.log('PASS: upgrading an existing PostgreSQL schema queues saved history and interrupted answers')
}

async function measureIndex(count) {
  // Prime the model so the throughput excludes model download and cold startup.
  const deadline = performance.now() + 240_000
  while (true) {
    const health = await fetch(new URL('/health', embeddings), { signal: AbortSignal.timeout(2000) }).catch(() => null)
    if (health?.ok) break
    assert.ok(performance.now() < deadline, 'the embedding model did not become ready')
    await delay(1000)
  }
  await post(embeddings, { inputs: ['query: 起動確認'] })
  assert.equal(sql('SELECT count(*) FROM sessions'), '0', 'use an empty benchmark database')
  const targets = examples.map(([text], i) => `(${i + 1}, ${sqlText(text)})`).join(', ')
  const topics = distractors.map(([label, text], i) => `(${i}, ${sqlText(label)}, ${sqlText(text)})`).join(', ')
  const start = performance.now()
  sql(`
    BEGIN;
    INSERT INTO sessions (id, name, position) VALUES ('${session}', 'ベクトル検索測定用', 0);
    WITH targets (n, prompt) AS (VALUES ${targets}),
         topics (topic, label, body) AS (VALUES ${topics}),
         corpus AS (
           SELECT n, prompt, '設定手順を確認してから作業を進める。' AS answer FROM targets
           UNION ALL
           SELECT n, label || 'についての記録 ' || n, body || ' 記録番号 ' || n
           FROM generate_series(${examples.length + 1}, ${count}) AS n
           JOIN topics ON n % ${distractors.length} = topic
         )
    INSERT INTO turns (id, session_id, prompt, answer, state, agent, connection_id, model, effort)
    SELECT md5('vector-benchmark-' || n)::uuid, '${session}', prompt, answer, 'done',
           '{}'::jsonb, '${session}', 'benchmark-fixture', 'default' FROM corpus;
    COMMIT;
  `)
  const expected = count * 2
  for (let lastProgress = -1; performance.now() - start < 900_000;) {
    const [ready, pending, chunks] = sql(`
      SELECT count(*) FILTER (WHERE next_attempt_at IS NULL),
             count(*) FILTER (WHERE next_attempt_at IS NOT NULL),
             (SELECT count(*) FROM message_embeddings) FROM message_embedding_jobs
    `).split('|').map(Number)
    const elapsed = (performance.now() - start) / 1000
    if (ready === expected) {
      console.log(JSON.stringify({
        messages: ready, chunks, elapsed_s: +elapsed.toFixed(2), messages_per_s: +(ready / elapsed).toFixed(2),
      }))
      return
    }
    if (Math.floor(elapsed / 10) > lastProgress) {
      lastProgress = Math.floor(elapsed / 10)
      console.log(`indexing ${ready}/${expected}, ${pending} pending, ${elapsed.toFixed(1)} s`)
    }
    await delay(1000)
  }
  throw new Error('the benchmark corpus did not finish indexing within 15 minutes')
}

async function measureSearch() {
  const login = await post(`${app}/api/login`, {
    email: 'verify@example.com', password: 'ackchat-compose-verification',
  }, { 'X-AckChat': '1' })
  const cookie = login.headers.get('set-cookie').split(';')[0]
  const search = async (query, mode) => {
    const url = `${app}/api/search?${new URLSearchParams({ q: query, mode })}`
    const response = await fetch(url, { headers: { Cookie: cookie }, signal: AbortSignal.timeout(timeout) })
    assert.equal(response.status, 200, `${mode} ${query}`)
    return response.json()
  }
  const ids = sql(`SELECT md5('vector-benchmark-' || n)::uuid FROM generate_series(1, ${examples.length}) n`).split(/\r?\n/)
  const ranks = async mode => {
    const result = []
    for (const [i, [, query]] of examples.entries()) {
      const hits = await search(query, mode)
      result.push(hits.findIndex(hit => hit.id === ids[i] && hit.role === 'user') + 1)
    }
    return {
      hit_at_1: result.filter(rank => rank === 1).length,
      hit_at_5: result.filter(rank => rank > 0 && rank <= 5).length,
      mrr: +(result.reduce((sum, rank) => sum + (rank ? 1 / rank : 0), 0) / result.length).toFixed(3),
      ranks: result,
    }
  }
  const vector = await ranks('vector')
  const exact = await ranks('exact')
  const fuzzy = await ranks('fuzzy')
  console.log(JSON.stringify({ relevance_queries: examples.length, vector, exact, fuzzy }))
  assert.ok(vector.hit_at_5 > exact.hit_at_5 && vector.hit_at_5 > fuzzy.hit_at_5)

  const embeddingTimes = []
  for (let i = 0; i < 40; i++) {
    const query = examples[i % examples.length][1]
    const start = performance.now()
    const response = await post(embeddings, { inputs: [`query: ${query}`], normalize: true, truncate: true })
    const [coords] = await response.json()
    assert.equal(coords.length, 384)
    embeddingTimes.push(performance.now() - start)
  }
  console.log(JSON.stringify({ embedding: timings(embeddingTimes) }))

  sql('CREATE EXTENSION IF NOT EXISTS pg_stat_statements; SELECT pg_stat_statements_reset();')
  const searchTimes = []
  const start = performance.now()
  console.log('measuring sequential vector search for 30 seconds')
  while (performance.now() - start < 30_000) {
    const query = examples[searchTimes.length % examples.length][1]
    const requestStart = performance.now()
    await search(query, 'vector')
    searchTimes.push(performance.now() - requestStart)
  }
  const elapsed = (performance.now() - start) / 1000
  const database = JSON.parse(sql(`
    SELECT json_build_object('count', sum(calls), 'average_ms',
      round((sum(total_exec_time) / sum(calls))::numeric, 2), 'max_ms', round(max(max_exec_time)::numeric, 2))
    FROM pg_stat_statements WHERE query LIKE 'WITH best_chunks AS (%'
  `))
  console.log(JSON.stringify({ search: timings(searchTimes), searches_per_s: +(searchTimes.length / elapsed).toFixed(2), database }))
}

if (process.argv[2] === 'migration') {
  verifyMigration()
} else if (process.argv[2] === 'index') {
  const count = Number(process.argv[3] ?? 1000)
  assert.ok(Number.isInteger(count) && count >= examples.length && count <= 100_000)
  await measureIndex(count)
} else {
  assert.equal(process.argv[2], 'search')
  await measureSearch()
}
