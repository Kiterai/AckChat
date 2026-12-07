<script setup>
import { computed, nextTick, ref, watch } from 'vue'
import { api } from './api'
import { conversationJson, downloadData } from './data-transfer'
import { settingsSections } from './routes'
import Modal from './Modal.vue'

const props = defineProps({ email: String, agents: Array, connections: Array, chatgptOrigin: String, configuredSearch: Array, section: String, reload: Function, reloadLibrary: Function })
const emit = defineEmits(['account', 'logout', 'section'])
const dataOperation = defineModel('dataOperation', { type: String, required: true })
const backends = { codex: 'Codex CLI', claude: 'Claude Code CLI', gemini: 'Gemini CLI', opencode: 'OpenCode CLI' }
const externalSearchProviders = { tavily: 'Tavily', exa: 'Exa', firecrawl: 'FireCrawl', brave: 'Brave Search' }
const searchProviders = { ...externalSearchProviders, native: 'モデル組み込み' }
const searchKeys = ref({})
const error = ref('')
const notice = ref('')
const chatgptWelcome = ref(false)
const chatgptHere = computed(() => location.origin === props.chatgptOrigin)
const chatgptStatuses = {
  connected: '接続済み',
  no_plan: 'プラン利用の許可なし',
  signed_out: 'ログアウト済み',
  reauth: '再ログインが必要',
}
const busy = ref(false)
const agent = ref(null)
const account = ref({ email: props.email, password: '', confirmation: '' })
const compatibility = ref({ base: '', key: '' })
const anthropic = ref({ key: '' })
const importSources = { chatgpt: 'ChatGPT', claude: 'Claude' }
const importFile = ref(null)
let importSource
const mode = computed({
  get: () => agent.value?.backend === 'api' ? 'api' : 'cli',
  set: value => { agent.value.backend = value === 'api' ? 'api' : 'codex' },
})
watch(() => props.section, async section => {
  error.value = ''
  notice.value = ''
  if (section !== 'model-provider') return
  const url = new URL(location.href)
  const status = url.searchParams.get('chatgpt')
  if (!status) return
  url.searchParams.delete('chatgpt')
  history.replaceState(history.state, '', url)
  switch (status) {
    case 'welcome':
      await nextTick()
      chatgptWelcome.value = props.section === 'model-provider'
      break
    case 'connected': notice.value = 'ChatGPT に接続しました。'; break
    case 'no_plan': notice.value = 'ChatGPT にログインしました。プランでモデルを使うには利用を許可してください。'; break
    case 'denied': notice.value = 'ChatGPT への接続はキャンセルされました。'; break
    case 'retry': error.value = 'ChatGPT の認証コードを使えませんでした。もう一度お試しください。'; break
    case 'different_account': error.value = '登録済みの接続とは異なる ChatGPT アカウントです。'; break
    default: error.value = 'ChatGPT に接続できませんでした。もう一度お試しください。'
  }
}, { immediate: true })

function openAgent(item) {
  error.value = ''
  agent.value = {
    id: null, name: '', backend: 'api', system_prompt: '', time_info: false, model_info: false,
    python_enabled: false,
    tool_context_turns: 0, tool_context_permanent: false, tool_history_enabled: true,
    web_search_enabled: false, web_search_provider: props.configuredSearch?.[0] ?? 'native', ...item,
  }
}

function cancelAgent() {
  agent.value = null
  error.value = ''
}

async function action(operation) {
  busy.value = true
  error.value = ''
  notice.value = ''
  try {
    await operation()
  } catch (failure) {
    error.value = failure.message
  } finally {
    busy.value = false
  }
}

function saveAgent() {
  action(async () => {
    const { id, name, backend, system_prompt, time_info, model_info, python_enabled, web_search_enabled, web_search_provider,
      tool_context_turns, tool_context_permanent, tool_history_enabled } = agent.value
    await api(id ? `/agents/${id}` : '/agents', id ? 'PATCH' : 'POST', {
      name, backend, system_prompt: backend === 'api' ? system_prompt : '',
      time_info, model_info, python_enabled, web_search_enabled, web_search_provider,
      tool_context_turns: tool_context_turns === '' ? 0 : tool_context_turns,
      tool_context_permanent, tool_history_enabled,
    })
    agent.value = null
    await props.reload()
  })
}

function removeAgent(item) {
  if (!confirm(`「${item.name}」を削除しますか？`)) return
  action(async () => {
    await api(`/agents/${item.id}`, 'DELETE')
    if (agent.value?.id === item.id) agent.value = null
    await props.reload()
  })
}

function saveConnection(kind, form) {
  action(async () => {
    await api('/connections', 'POST', {
      kind, base: form.base, key: form.key.trim(),
    })
    form.key = ''
    await props.reload()
  })
}

function saveSearchKey(provider) {
  action(async () => {
    await api(`/web-search/${provider}`, 'POST', { key: searchKeys.value[provider] })
    delete searchKeys.value[provider]
    await props.reload()
  })
}

function connectionName(item) {
  if (item.kind === 'openai_oauth') return `OpenAI (OAuth) — ${item.chatgpt_email ?? 'ChatGPT'} [${item.id.slice(0, 8)}]`
  if (item.kind === 'anthropic') return 'Anthropic (API Key)'
  if (item.base === 'https://api.openai.com/v1') return 'OpenAI (API Key)'
  return `OpenAI API互換 (${item.base})`
}

function authorizeChatgpt(item) {
  action(async () => {
    const { url } = await api('/chatgpt/authorize', 'POST', { connection_id: item?.id })
    location.assign(url)
  })
}

function signOutChatgpt(item) {
  action(async () => {
    const { revocation_confirmed } = await api(`/chatgpt/${item.id}/sign-out`, 'POST')
    await props.reload()
    if (!revocation_confirmed) {
      notice.value = 'AckChat ではログアウトしました。ChatGPT 側の失効を確認できなかったため、必要に応じて ChatGPT の設定で接続を解除してください。'
    }
  })
}

function removeConnection(item) {
  if (!confirm(`${connectionName(item)} の接続を削除しますか？`)) return
  action(async () => {
    await api(`/connections/${item.id}`, 'DELETE')
    await props.reload()
  })
}

function saveAccount() {
  action(async () => {
    if (account.value.password !== account.value.confirmation) throw new Error('パスワードの確認が一致しません')
    const result = await api('/account', 'PATCH', {
      email: account.value.email, password: account.value.password,
    })
    account.value = { email: result.email, password: '', confirmation: '' }
    emit('account', result.email)
  })
}

async function exportData() {
  if (dataOperation.value) return
  dataOperation.value = 'export'
  error.value = ''
  try {
    await downloadData()
  } catch (failure) {
    error.value = failure.message
  } finally {
    dataOperation.value = ''
  }
}

function chooseImport(source) {
  importSource = source
  importFile.value.click()
}

async function importData(event) {
  const input = event.target
  const file = input.files[0]
  input.value = ''
  if (!file || dataOperation.value) return
  const source = importSource
  dataOperation.value = source
  error.value = ''
  let counts
  try {
    counts = await api(`/data/import/${source}`, 'POST', await conversationJson(file))
    await props.reloadLibrary()
  } catch (failure) {
    error.value = failure.message
  } finally {
    dataOperation.value = ''
  }
  if (counts) {
    const { imported, duplicates, unsupported } = counts
    alert(`インポートが完了しました。\n追加: ${imported}件 / 取り込み済み: ${duplicates}件 / テキストのない会話: ${unsupported}件`)
  }
}
</script>

<template>
  <div class="settings">
    <nav aria-label="設定項目">
      <button v-for="(name, id) in settingsSections" :key="id" :aria-pressed="section === id" @click="emit('section', id)">{{ name }}</button>
    </nav>
    <section class="settings-content">
      <p v-if="error" class="error" role="alert">{{ error }}</p>
      <p v-if="notice" role="status">{{ notice }}</p>
      <template v-if="section === 'agents'">
        <h3>定義済みのエージェント</h3>
        <table>
          <tbody>
            <tr v-for="item in agents" :key="item.id">
              <td>{{ item.name }}</td>
              <td><button :disabled="busy || agent?.id === item.id" @click="openAgent(item)">編集</button></td>
              <td><button :disabled="busy" @click="removeAgent(item)">削除</button></td>
            </tr>
          </tbody>
        </table>
        <button :disabled="busy || agent?.id === null" @click="openAgent()">+新規エージェント</button>
        <form v-if="agent" class="list-form" @submit.prevent="saveAgent">
          <hr>
          <label><span>表示名</span><input v-model="agent.name" required maxlength="120"></label>
          <label><span>バックエンド</span>
            <select v-model="mode"><option value="cli">CLIバックエンド</option><option value="api">APIバックエンド</option></select>
          </label>
          <label v-if="mode === 'cli'"><span>使用エージェント</span>
            <select v-model="agent.backend"><option v-for="(name, id) in backends" :key="id" :value="id">{{ name }}</option></select>
          </label>
          <template v-else>
             <label class="multiline"><span>システムプロンプト</span><textarea v-model="agent.system_prompt" rows="4"></textarea></label>
             <div class="web-search-setting">
               <span>Tool Callの<br>コンテキスト保持</span>
               <div>
                 <label class="web-search-controls">
                   直近
                   <input v-model="agent.tool_context_permanent" type="checkbox" role="switch" aria-label="Tool Callのコンテキストを永続保持">
                   永続
                 </label>
                 <label class="web-search-controls">
                   <input v-model.number="agent.tool_context_turns" type="number" min="0" max="2147483647" step="1"
                     :disabled="agent.tool_context_permanent" required aria-label="Tool Callのコンテキストを保持するターン数">
                   ターン
                 </label>
               </div>
             </div>
             <label class="switch-row"><span>過去のTool Call結果の参照</span><input v-model="agent.tool_history_enabled" type="checkbox" role="switch"></label>
            <div class="web-search-setting">
              <label for="agent-web-search">Web検索</label>
              <div class="web-search-controls">
                <input id="agent-web-search" v-model="agent.web_search_enabled" type="checkbox" role="switch">
                <select v-model="agent.web_search_provider" :disabled="!agent.web_search_enabled" aria-label="Web検索の提供元">
                   <option v-for="(name, id) in searchProviders" :key="id" :value="id"
                     :disabled="id !== 'native' && !configuredSearch?.includes(id)">{{ name }}</option>
                </select>
              </div>
            </div>
            <label class="switch-row"><span>現在時刻の取得</span><input v-model="agent.time_info" type="checkbox" role="switch"></label>
            <label class="switch-row"><span>モデル情報の取得</span><input v-model="agent.model_info" type="checkbox" role="switch"></label>
            <label class="switch-row"><span>Python実行</span><input v-model="agent.python_enabled" type="checkbox" role="switch"></label>
          </template>
          <div class="settings-actions">
            <button :disabled="busy">{{ agent.id ? '適用' : '+追加' }}</button>
            <button class="danger" type="button" :disabled="busy" @click="cancelAgent">キャンセル</button>
          </div>
        </form>
      </template>
      <template v-else-if="section === 'model-provider'">
        <h3>接続済み</h3>
        <p v-if="!connections.length" class="muted">登録されているモデルプロバイダはありません</p>
        <ul v-else class="connections">
          <li v-for="item in connections" :key="item.id">
            <span>
              {{ connectionName(item) }}
              <small v-if="item.chatgpt_status" class="muted">（{{ chatgptStatuses[item.chatgpt_status] }}）</small>
            </span>
            <div v-if="item.kind === 'openai_oauth'" class="settings-actions">
              <button v-if="item.chatgpt_status !== 'connected'" data-oai-siwc-button :disabled="busy || !chatgptHere" @click="authorizeChatgpt(item)">
                {{ item.chatgpt_status === 'no_plan' ? 'プラン利用を許可' : '再ログイン' }}
              </button>
              <button v-if="item.chatgpt_status === 'signed_out'" :disabled="busy" @click="removeConnection(item)">削除</button>
              <button v-else :disabled="busy" @click="signOutChatgpt(item)">ログアウト</button>
            </div>
            <button v-else :disabled="busy" @click="removeConnection(item)">削除</button>
          </li>
        </ul>
        <hr>
        <h3>接続の追加</h3>
        <h4>OpenAI OAuth</h4>
        <p>対象モデルへのリクエストに ChatGPT プランを利用できます。<a href="https://chatgpt.com/settings/usage" target="_blank" rel="noopener noreferrer">利用状況を管理</a></p>
        <button class="chatgpt-sign-in" data-oai-siwc-button :disabled="busy || !chatgptHere" @click="authorizeChatgpt()">
          <img src="/chatgpt-logo.svg" alt="" width="18" height="18"> Sign in with ChatGPT
        </button>
        <p v-if="!chatgptHere && chatgptOrigin" class="muted">
          接続するには AckChat が動いている端末で <a :href="`${chatgptOrigin}/settings/model-provider`">{{ chatgptOrigin }}</a> を開いてください。
        </p>
        <Modal v-if="chatgptWelcome" title="ChatGPT プランを利用できます" @close="chatgptWelcome = false">
          <p>ChatGPT 接続で選んだ対象モデルへのリクエストには、ChatGPT プランが使われます。</p>
          <p><a href="https://chatgpt.com/settings/usage" target="_blank" rel="noopener noreferrer">利用状況を管理</a></p>
          <button @click="chatgptWelcome = false">OK</button>
        </Modal>
        <h4>Anthropic</h4>
        <form class="connection-inline" autocomplete="off" @submit.prevent="saveConnection('anthropic', anthropic)">
          <input v-model="anthropic.key" class="api-key-input" type="text" placeholder="APIキー"
            aria-label="Anthropic APIキー" autocapitalize="off" spellcheck="false" required>
          <button :disabled="busy">+追加</button>
        </form>
        <h4>OpenAI互換API</h4>
        <form autocomplete="off" @submit.prevent="saveConnection('responses', compatibility)">
          <input v-model="compatibility.base" type="url" placeholder="base URL" aria-label="base URL" required>
          <div class="connection-inline">
            <input v-model="compatibility.key" class="api-key-input" type="text" placeholder="APIキー"
              aria-label="OpenAI互換APIキー" autocapitalize="off" spellcheck="false" required>
            <button :disabled="busy">+追加</button>
          </div>
        </form>
      </template>
      <template v-else-if="section === 'cli-agents'">
        <p class="muted">CLI の接続は準備中です。</p>
        <h4>Codex</h4>
        <button disabled>+ChatGPT Subscription</button>
        <h4>Claude Code</h4>
        <button disabled>+Claude Subscription</button>
        <button disabled>+Anthropic Console</button>
      </template>
      <template v-else-if="section === 'web-search'">
        <template v-for="(name, id) in externalSearchProviders" :key="id">
          <h4>{{ name }} <small v-if="configuredSearch?.includes(id)" class="muted">設定済み</small></h4>
          <form class="connection-inline" autocomplete="off" @submit.prevent="saveSearchKey(id)">
            <input v-model="searchKeys[id]" class="api-key-input" type="text" placeholder="APIキー"
              :aria-label="`${name} APIキー`" autocapitalize="off" spellcheck="false" maxlength="4096" required>
            <button :disabled="busy || !searchKeys[id]?.trim()">設定</button>
          </form>
        </template>
      </template>
      <template v-else-if="section === 'data'">
        <h3>データのエクスポート</h3>
        <button class="export-button" :disabled="!!dataOperation" :aria-busy="dataOperation === 'export'" @click="exportData">
          <span v-if="dataOperation === 'export'" class="spinner" aria-hidden="true"></span>JSON形式でエクスポート
        </button>
        <h3>データのインポート</h3>
        <input ref="importFile" type="file" accept=".json,.zip,application/json,application/zip" hidden @change="importData">
        <div class="import-buttons">
          <button v-for="(name, source) in importSources" :key="source" :disabled="!!dataOperation"
            :aria-busy="dataOperation === source" @click="chooseImport(source)">{{ name }}からデータをインポート</button>
        </div>
      </template>
      <form v-else class="list-form" @submit.prevent="saveAccount">
        <label><span>メールアドレス</span><input v-model="account.email" type="email" required></label>
        <label><span>パスワード</span><input v-model="account.password" type="password" minlength="8" autocomplete="new-password"></label>
        <label><span>パスワード(確認)</span><input v-model="account.confirmation" type="password" autocomplete="new-password"></label>
        <hr>
        <div class="settings-actions">
          <button :disabled="busy">適用</button>
          <button class="danger" type="button" :disabled="busy" @click="action(async () => { await api('/logout', 'POST'); emit('logout') })">ログアウト</button>
        </div>
      </form>
    </section>
  </div>
</template>
