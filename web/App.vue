<script setup>
import { computed, nextTick, onMounted, onUnmounted, ref, watch } from 'vue'
import { api } from './api'
import Icon from './Icon.vue'
import MessageMarkdown from './MessageMarkdown.vue'
import Modal from './Modal.vue'
import Search from './Search.vue'
import Settings from './Settings.vue'
import { chatUrl, readChatRoute, settingsSections } from './routes'
import { answerParts, indexThread, latestLeaf, threadPath } from './thread'

const email = ref('')
const ready = ref(false)
const credentials = ref({ email: '', password: '' })
const error = ref('')
const items = ref([])
const settings = ref({ agents: [], connections: [], recent: [] })
const session = ref(null)
const draftGroupId = ref(null)
const turns = ref([])
const leaf = ref(null)
const branch = ref(null)
const expanded = ref(null)
const collapsedGroups = ref(new Set())
const draft = ref('')
const composer = ref(null)
const historyElement = ref(null)
const ctrl = ref(false)
const pending = ref(false)
const stopping = ref(null)
const agentId = ref('')
const modelId = ref('')
const loadingModels = ref(false)
const effort = ref('default')
const access = ref('none')
const effortMenu = ref(null)
const accessLabel = '過去の会話の参照'
const accessNames = { none: 'なし', group: 'フォルダ内', all: '全て' }
const sizeNumber = new Intl.NumberFormat('ja-JP', { maximumFractionDigits: 2 })
const fileIcons = {
  png: 'image', jpg: 'image', jpeg: 'image', gif: 'image', webp: 'image', svg: 'image',
  zip: 'archive', tar: 'archive', gz: 'archive', '7z': 'archive',
  txt: 'file-text', md: 'file-text', pdf: 'file-text', docx: 'file-text',
  csv: 'file-text', xlsx: 'file-text', py: 'file-text', json: 'file-text',
}

function fileIcon(name) {
  const extension = name.includes('.') ? name.split('.').at(-1).toLowerCase() : ''
  return Object.hasOwn(fileIcons, extension) ? fileIcons[extension] : 'file'
}

function fileSize(bytes) {
  const units = ['B', 'KB', 'MB', 'GB']
  let value = bytes
  let unit = 0
  while (value >= 1000 && unit < units.length - 1) {
    value /= 1000
    unit++
  }
  return `${sizeNumber.format(value)} ${units[unit]}`
}

const modal = ref('')
const groupName = ref('')
const groupError = ref('')
const creatingGroup = ref(false)
const settingsSection = ref('agents')
const dataOperation = ref('')
const filter = ref('')
const detail = ref(null)
const context = ref(null)
const rename = ref(null)
const dragging = ref(null)
const touchTarget = ref(null)
const left = ref(false)
const right = ref(false)
const leftWidth = ref(null)
const rightWidth = ref(null)
const leftDrawer = ref(null)
const libraryList = ref(null)
const rightDrawer = ref(null)
const swipe = ref(null)
const mobile = matchMedia('(max-width: 700px)')
const reducedMotion = matchMedia('(prefers-reduced-motion: reduce)')
const swipeSampleWindow = 80
const swipeCoastDuration = 160
const swipeFlickDuration = 100
const swipeFlickSpeed = 0.6 // px/ms
const dark = ref(localStorage.getItem('ackchat-theme') === 'dark')
let source
let selection = 0
let retry
let touch
let swipeFrame = null
let libraryRevision = 0
let chatLocation

const tree = computed(() => indexThread(turns.value))
const path = computed(() => threadPath(tree.value, leaf.value))
const rootVersions = computed(() => tree.value.children.get(null) ?? [])
const sidebarPath = computed(() => {
  const index = path.value.findIndex(turn => turn.id === expanded.value)
  return index < 0 ? path.value : path.value.slice(0, index + 1)
})
const activeTurn = computed(() => turns.value.find(turn => turn.state === 'running'))
const running = computed(() => Boolean(activeTurn.value))
const branchOrdinal = computed(() => tree.value.byId.get(branch.value)?.ordinal ?? Infinity)
const currentSession = computed(() => items.value.find(item => item.id === session.value))
const title = computed(() => currentSession.value?.name ?? '新規チャット')
const currentGroup = computed(() => {
  const id = currentSession.value ? currentSession.value.group_id : draftGroupId.value
  return items.value.find(item => item.is_group && item.id === id)
})
const availableAccess = computed(() => {
  if (!settings.value.history_search_available) return ['none']
  return currentGroup.value ? ['none', 'group', 'all'] : ['none', 'all']
})
const librarySections = computed(() => items.value.filter(item => !item.group_id).map(item => ({
  item,
  children: item.is_group ? items.value.filter(child => child.group_id === item.id) : [],
})))
const apiAgents = computed(() => settings.value.agents.filter(agent => agent.backend === 'api'))
const recentAgents = computed(() => recentItems(apiAgents.value, settings.value.recent.map(row => row.agent_id)))
const agent = computed(() => apiAgents.value.find(item => item.id === agentId.value)
  ?? recentAgents.value[0] ?? apiAgents.value[0])
const modelConnections = computed(() => settings.value.connections.map(connection => ({
  id: connection.id,
  name: modelConnectionName(connection),
  models: connection.models.map(modelId => ({
    id: `${connection.id}:${modelId}`,
    modelId,
    name: Object.hasOwn(connection.model_names ?? {}, modelId) ? connection.model_names[modelId] : modelId,
    connection,
  })),
})))
const models = computed(() => modelConnections.value.flatMap(connection => connection.models))
const recentModels = computed(() => recentItems(models.value, settings.value.recent
  .filter(row => row.agent_id === agent.value?.id)
  .map(row => `${row.connection_id}:${row.model}`)))
const model = computed(() => models.value.find(item => item.id === modelId.value)
  ?? recentModels.value[0] ?? models.value[0])
const efforts = computed(() => {
  const current = model.value
  const catalog = current?.connection.model_efforts ?? {}
  const options = current && Object.hasOwn(catalog, current.modelId) ? catalog[current.modelId].options : []
  return ['default', ...options.filter(option => option !== 'none')]
})
const recentChoices = computed(() => modal.value === 'agent' ? recentAgents.value : recentModels.value)
const shownAgents = computed(() => apiAgents.value.filter(item => item.name.includes(filter.value))
  .sort((a, b) => a.name.localeCompare(b.name)))
const shownModelConnections = computed(() => modelConnections.value.map(connection => ({
  ...connection,
  models: connection.models.filter(item => item.name.includes(filter.value))
    .sort((a, b) => a.modelId.localeCompare(b.modelId)),
})).filter(connection => connection.models.length)
  .sort((a, b) => a.name.localeCompare(b.name)))
const unavailable = computed(() => running.value || pending.value || !agent.value || !model.value)

watch(dark, value => {
  document.documentElement.dataset.theme = value ? 'dark' : 'light'
  localStorage.setItem('ackchat-theme', value ? 'dark' : 'light')
}, { immediate: true })
watch([modal, title], ([dialog, chatTitle]) => {
  document.title = `AckChat - ${dialog === 'settings' ? '設定' : chatTitle}`
}, { immediate: true })
watch(efforts, list => {
  if (!list.includes(effort.value)) effort.value = 'default'
})
watch(availableAccess, list => {
  if (!list.includes(access.value)) access.value = 'none'
})
watch(() => Boolean(email.value), (signedIn, _, cleanup) => {
  if (!signedIn) return
  const stream = new EventSource('/api/library/stream')
  let retryTimer
  function refresh() {
    clearTimeout(retryTimer)
    reloadLibrary().catch(failure => {
      if (stream.readyState === EventSource.CLOSED) return
      if (failure.status === 401) {
        report(failure)
      } else {
        clearTimeout(retryTimer)
        retryTimer = setTimeout(refresh, 1500)
      }
    })
  }
  stream.onmessage = refresh
  cleanup(() => {
    stream.close()
    clearTimeout(retryTimer)
  })
})

function report(failure) {
  if (failure.status === 401) clearAccount()
  error.value = failure.message
}

function recentItems(items, ids) {
  const byId = new Map(items.map(item => [item.id, item]))
  return [...new Set(ids)].map(id => byId.get(id)).filter(Boolean).slice(0, 5)
}

async function reloadLibrary() {
  const revision = ++libraryRevision
  const list = await api('/library')
  if (revision !== libraryRevision) return
  const ids = new Set(list.map(item => item.id))
  const removedSession = currentSession.value && !ids.has(session.value)
  items.value = list
  if (!ids.has(draftGroupId.value)) draftGroupId.value = null
  for (const id of collapsedGroups.value) {
    if (!ids.has(id)) collapsedGroups.value.delete(id)
  }
  if (removedSession && readChatRoute(chatLocation ?? '')?.id === session.value) {
    if (modal.value === 'settings') {
      chatLocation = '/'
      setAddress(location.pathname, null, true)
      resetChat()
    } else {
      newChat(true)
    }
  }
}

async function reloadSettings() {
  settings.value = await api('/agents')
}

function modelConnectionName({ kind, base, id, chatgpt_email }) {
  if (kind === 'openai_oauth') return `OpenAI (OAuth) — ${chatgpt_email ?? 'ChatGPT'} [${id.slice(0, 8)}]`
  const name = kind === 'anthropic' ? 'Anthropic' : 'OpenAI互換API'
  return `${name} (${base})`
}

async function openModelPicker() {
  filter.value = ''
  modal.value = 'model'
  if (loadingModels.value) return
  loadingModels.value = true
  try {
    await reloadSettings()
  } catch (failure) {
    report(failure)
  } finally {
    loadingModels.value = false
  }
}

async function initialize() {
  try {
    const account = await api('/account')
    email.value = account.email
    await Promise.all([reloadLibrary(), reloadSettings()])
    ready.value = true
    await syncRoute()
  } catch (failure) {
    if (failure.status !== 401) report(failure)
  } finally {
    ready.value = true
  }
}

async function login() {
  pending.value = true
  error.value = ''
  try {
    const account = await api('/login', 'POST', credentials.value)
    email.value = account.email
    credentials.value.password = ''
    await Promise.all([reloadLibrary(), reloadSettings()])
    await syncRoute()
  } catch (failure) {
    report(failure)
  } finally {
    pending.value = false
  }
}

function clearAccount() {
  resetChat()
  chatLocation = undefined
  libraryRevision++
  email.value = ''
  modal.value = ''
  settings.value = { agents: [], connections: [], recent: [] }
  items.value = []
  collapsedGroups.value.clear()
}

function resetChat() {
  selection++
  source?.close()
  session.value = null
  draftGroupId.value = null
  turns.value = []
  leaf.value = null
  branch.value = null
  expanded.value = null
  draft.value = ''
  applyTurnSettings()
  error.value = ''
  retry = null
  left.value = false
  right.value = false
}

function selectDraftGroup(item) {
  if (!session.value && draftGroupId.value === item.id) {
    if (!collapsedGroups.value.delete(item.id)) collapsedGroups.value.add(item.id)
    return
  }
  if (chatLocation !== '/') newChat()
  draftGroupId.value = item.id
  left.value = false
}

async function scrollTo(id, role = 'user') {
  await nextTick()
  if (id) {
    document.getElementById(`${role}-${id}`)?.scrollIntoView({ block: 'start' })
  } else if (historyElement.value) {
    historyElement.value.scrollTop = historyElement.value.scrollHeight
  }
}

function setAddress(address, state = null, replace = false) {
  if (replace) history.replaceState(state, '', address)
  else if (`${location.pathname}${location.hash}` !== address) history.pushState(state, '', address)
}

function newChat(replace = false) {
  setAddress('/', null, replace)
  chatLocation = '/'
  modal.value = ''
  resetChat()
}

function navigateChat(id, target, role, options) {
  chatLocation = chatUrl(id, target, role)
  setAddress(chatLocation)
  modal.value = ''
  return openSession(id, target, role, options)
}

function selectSearchHit(hit) {
  return navigateChat(hit.session_id, hit.id, hit.role, { centerInLibrary: true })
}

function centerLibraryRow(id) {
  const list = libraryList.value
  const row = list?.querySelector(`[data-library-item="${CSS.escape(id)}"]`)
  if (!row) return
  const bounds = row.getBoundingClientRect()
  const rowCenter = bounds.top + bounds.height / 2
  const listCenter = list.getBoundingClientRect().top + list.clientTop + list.clientHeight / 2
  list.scrollTop += rowCenter - listCenter
}

async function syncRoute() {
  if (!email.value) return
  const section = location.pathname.startsWith('/settings/') ? location.pathname.slice('/settings/'.length) : ''
  const showSettings = location.pathname === '/settings' || Object.hasOwn(settingsSections, section)
  const address = showSettings ? history.state?.chatLocation ?? '/' : `${location.pathname}${location.hash}`
  modal.value = showSettings ? 'settings' : ''
  if (showSettings) settingsSection.value = section || 'agents'
  if (address === chatLocation) return
  chatLocation = address
  const route = readChatRoute(address)
  if (route) await openSession(route.id, route.target, route.role)
  else resetChat()
}

function openSettings() {
  setAddress('/settings', { chatLocation: chatLocation ?? '/' })
  syncRoute()
}

function changeSettings(section) {
  setAddress(`/settings/${section}`, history.state, true)
  settingsSection.value = section
}

function closeModal() {
  if (modal.value === 'create-group' && creatingGroup.value) return
  if (modal.value !== 'settings') {
    modal.value = ''
  } else if (history.state?.chatLocation) {
    modal.value = ''
    history.back()
  } else {
    setAddress('/', null, true)
    syncRoute()
  }
}

async function openSession(id, target, role, { centerInLibrary = false } = {}) {
  const request = ++selection
  source?.close()
  try {
    const data = await api(`/sessions/${id}`)
    if (request !== selection) return
    if (centerInLibrary && data.group_id) collapsedGroups.value.delete(data.group_id)
    if (session.value !== id) {
      draft.value = ''
      retry = null
    }
    session.value = id
    draftGroupId.value = data.group_id
    error.value = ''
    turns.value = data.turns
    branch.value = null
    expanded.value = null
    const foundTarget = tree.value.byId.has(target) ? target : null
    leaf.value = latestLeaf(tree.value, foundTarget)
    applyTurnSettings(tree.value.byId.get(leaf.value))
    left.value = false
    const active = turns.value.find(turn => turn.state === 'running')
    if (active) follow(active.id, request)
    await scrollTo(role ? foundTarget : null, role)
    if (request !== selection) return
    if (centerInLibrary) centerLibraryRow(id)
    if (target && !foundTarget) report(new Error('メッセージが見つかりません'))
  } catch (failure) {
    if (request === selection) {
      const active = turns.value.find(turn => turn.state === 'running')
      if (active) follow(active.id, request)
      chatLocation = undefined
      report(failure)
    }
  }
}

function follow(id, request) {
  const stream = new EventSource(`/api/turns/${id}/stream`)
  source = stream
  stream.onmessage = async event => {
    if (request !== selection) return stream.close()
    const update = JSON.parse(event.data)
    const turn = turns.value.find(item => item.id === id)
    const scroller = historyElement.value
    const atEnd = scroller && scroller.scrollHeight - scroller.scrollTop - scroller.clientHeight < 80
    if (turn) Object.assign(turn, update)
    if (atEnd) scrollTo()
    if (update.state !== 'running') {
      stream.close()
      try {
        await Promise.all([reloadLibrary(), reloadSettings()])
      } catch (failure) {
        report(failure)
      }
    }
  }
}

async function stopResponse() {
  const id = activeTurn.value?.id
  if (!id || stopping.value === id) return
  const request = selection
  stopping.value = id
  error.value = ''
  try {
    await api(`/turns/${id}/stop`, 'POST')
  } catch (failure) {
    if (selection === request) report(failure)
  } finally {
    if (stopping.value === id) stopping.value = null
  }
}

async function send() {
  if (unavailable.value || !draft.value.trim()) return
  pending.value = true
  error.value = ''
  const request = selection
  const parent = branch.value ? tree.value.byId.get(branch.value).parent_id : leaf.value
  const message = {
    session_id: session.value,
    group_id: !session.value || access.value === 'group' ? currentGroup.value?.id ?? null : null,
    parent_id: parent, prompt: draft.value, agent_id: agent.value.id,
    connection_id: model.value.connection.id, model: model.value.modelId, effort: effort.value, access: access.value,
  }
  const signature = JSON.stringify(message)
  if (retry?.signature !== signature) retry = { signature, id: crypto.randomUUID?.() ?? uuid() }
  try {
    const result = await api('/turns', 'POST', { ...message, id: retry.id })
    if (selection !== request) return
    retry = null
    if (draft.value === message.prompt) draft.value = ''
    await navigateChat(result.session_id, result.turn_id)
    await Promise.all([reloadLibrary(), running.value ? null : reloadSettings()])
  } catch (failure) {
    if (selection === request) report(failure)
  } finally {
    pending.value = false
  }
}

function uuid() {
  // randomUUID is restricted to secure contexts; getRandomValues also works on self-hosted HTTP.
  const bytes = crypto.getRandomValues(new Uint8Array(16))
  bytes[6] = (bytes[6] & 15) | 64
  bytes[8] = (bytes[8] & 63) | 128
  const value = [...bytes].map(byte => byte.toString(16).padStart(2, '0')).join('')
  return `${value.slice(0, 8)}-${value.slice(8, 12)}-${value.slice(12, 16)}-${value.slice(16, 20)}-${value.slice(20)}`
}

function prepare(turn) {
  if (unavailable.value) return
  if (draft.value && draft.value !== turn.prompt && !confirm('下書きを置き換えて分岐を準備しますか？')) return
  branch.value = turn.id
  applyTurnSettings(tree.value.byId.get(turn.parent_id))
  draft.value = turn.prompt
  composer.value?.focus()
}

function selectTurn(turn, { longest = false, keepExpanded = false } = {}) {
  const target = longest ? tree.value.longest.get(turn.id).leaf.id : latestLeaf(tree.value, turn.id)
  leaf.value = target
  branch.value = null
  expanded.value = keepExpanded ? turn.id : null
  applyTurnSettings(tree.value.byId.get(target))
  linkTurn(turn, target)
}

function linkTurn(turn, addressTurn = turn.id) {
  chatLocation = chatUrl(session.value, addressTurn)
  setAddress(chatLocation)
  scrollTo(turn.id)
}

function applyTurnSettings(turn) {
  agentId.value = turn?.agent.id ?? ''
  modelId.value = turn ? `${turn.connection_id}:${turn.model}` : ''
  effort.value = efforts.value.includes(turn?.effort) ? turn.effort : 'default'
  access.value = availableAccess.value.includes(turn?.access) ? turn.access : 'none'
}

function positionEffortMenu(event) {
  const button = event.currentTarget.getBoundingClientRect()
  effortMenu.value.style.left = `${button.left}px`
  effortMenu.value.style.bottom = `${innerHeight - button.top + 4}px`
}

function closeEffortMenu() {
  effortMenu.value?.hidePopover()
}

function version(turn, step) {
  const siblings = versions(turn)
  selectTurn(siblings[siblings.findIndex(item => item.id === turn.id) + step])
}

function versions(turn) {
  return tree.value.children.get(turn.parent_id) ?? []
}

function toggleBranches(turn) {
  expanded.value = expanded.value === turn.id ? null : turn.id
}

function choose(item) {
  if (modal.value === 'agent') agentId.value = item.id
  else modelId.value = item.id
  modal.value = ''
}

async function libraryAction(path, method, data) {
  try {
    await api(path, method, data)
    await reloadLibrary()
  } catch (failure) {
    report(failure)
  }
}

function openGroupDialog() {
  groupName.value = ''
  groupError.value = ''
  modal.value = 'create-group'
}

async function createGroup() {
  const name = groupName.value.trim()
  if (!name || creatingGroup.value) return
  creatingGroup.value = true
  groupError.value = ''
  try {
    await api('/groups', 'POST', { name })
    if (modal.value === 'create-group') modal.value = ''
  } catch (failure) {
    if (failure.status === 401) report(failure)
    else groupError.value = failure.message
    return
  } finally {
    creatingGroup.value = false
  }
  await reloadLibrary().catch(report)
}

function editContext(event, item) {
  const button = event.type === 'click' ? event.currentTarget.getBoundingClientRect() : null
  context.value = {
    item,
    x: Math.min(innerWidth - 155, button?.left ?? event.clientX),
    y: Math.min(innerHeight - 140, button?.bottom ?? event.clientY),
  }
}

function togglePin(item) {
  context.value = null
  libraryAction('/pin', 'POST', { id: item.id, pinned: !item.pinned })
}

function beginRename(item) {
  context.value = null
  rename.value = { id: item.id, name: item.name }
  nextTick(() => document.querySelector('.rename-input')?.select())
}

function itemPath(item) {
  return `/${item.is_group ? 'groups' : 'sessions'}/${item.id}`
}

async function saveName(item) {
  if (!rename.value) return
  const name = rename.value.name
  rename.value = null
  if (name.trim() && name !== item.name) await libraryAction(itemPath(item), 'PATCH', { name })
}

async function removeItem(item) {
  context.value = null
  const note = item.is_group ? '中のチャットはフォルダの外に移動します。' : 'すべての分岐が削除されます。'
  if (!confirm(`「${item.name}」を削除しますか？ ${note}`)) return
  await libraryAction(itemPath(item), 'DELETE')
}

function startDrag(event, item) {
  dragging.value = item
  event.dataTransfer.setData('text/plain', item.id)
  event.dataTransfer.effectAllowed = 'move'
}

function drop(group, before = null) {
  const item = dragging.value
  dragging.value = null
  if (item && item.id !== before && !(group && item.is_group)) {
    libraryAction('/order', 'POST', { id: item.id, group_id: group, before })
  }
}

function dropOn(event, target) {
  const bounds = event.currentTarget.getBoundingClientRect()
  const relativeY = (event.clientY - bounds.top) / bounds.height
  if (target.is_group && !dragging.value?.is_group && relativeY > 0.2 && relativeY < 0.8) {
    drop(target.id)
  } else {
    const siblings = items.value.filter(item => item.group_id === target.group_id && item.id !== dragging.value?.id)
    const before = relativeY < 0.5 ? target.id : siblings[siblings.findIndex(item => item.id === target.id) + 1]?.id
    drop(target.group_id, before ?? null)
  }
}

function touchDragStart(event, item) {
  if (!event.isPrimary) return
  dragging.value = item
  event.currentTarget.setPointerCapture(event.pointerId)
}

function touchDropTarget(event) {
  return document.elementFromPoint(event.clientX, event.clientY)?.closest('[data-library-item], .drop-end')
}

function touchDragMove(event) {
  if (!dragging.value) return
  const target = touchDropTarget(event)
  touchTarget.value = target?.dataset.libraryItem ?? (target ? 'end' : null)
  const list = event.currentTarget.closest('.library-list')
  const bounds = list.getBoundingClientRect()
  if (event.clientY < bounds.top + 30) list.scrollTop -= 12
  else if (event.clientY > bounds.bottom - 30) list.scrollTop += 12
}

function touchDragEnd(event) {
  if (!dragging.value) return
  const target = touchDropTarget(event)
  const item = items.value.find(entry => entry.id === target?.dataset.libraryItem)
  if (item && item.id !== dragging.value.id) {
    dropOn({ currentTarget: target, clientY: event.clientY }, item)
  } else if (target?.classList.contains('drop-end')) {
    drop(null)
  }
  clearTouchDrag()
}

function clearTouchDrag() {
  dragging.value = null
  touchTarget.value = null
}

function swipeStart(event) {
  if (swipeFrame !== null && event.touches.length === 1 && mobile.matches) finishSwipe()
  else cancelSwipe()
  if (event.touches.length !== 1 || modal.value || !mobile.matches
    || event.target.closest('.composer, .touch-handle, .resize-handle')) return
  const { clientX, clientY } = event.touches[0]
  touch = {
    x: clientX,
    y: clientY,
    openSide: left.value ? 'left' : right.value ? 'right' : null,
    samples: [{ x: clientX, time: event.timeStamp }],
  }
}

function updateSwipe({ clientX, clientY }, time) {
  if (!touch) return
  if (!mobile.matches) return cancelSwipe()
  touch.samples = touch.samples.filter(sample => time - sample.time <= swipeSampleWindow)
  const dx = clientX - touch.x
  if (!touch.side) {
    const dy = clientY - touch.y
    if (Math.max(Math.abs(dx), Math.abs(dy)) < 8) return
    if (Math.abs(dx) <= Math.abs(dy)) return cancelSwipe()
    touch.side = touch.openSide ?? (dx > 0 ? 'left' : 'right')
    touch.width = (touch.side === 'left' ? leftDrawer : rightDrawer).value.offsetWidth
    touch.direction = touch.side === 'left' ? 1 : -1
  }
  const distance = dx * touch.direction
  const progress = (touch.openSide ? 1 : 0) + distance / touch.width
  showSwipe(progress)
}

function showSwipe(progress) {
  swipe.value = { side: touch.side, progress: Math.max(0, Math.min(1, progress)) }
}

function swipeMove(event) {
  updateSwipe(event.touches[0], event.timeStamp)
  touch?.samples.push({ x: event.touches[0].clientX, time: event.timeStamp })
  if (swipe.value && event.cancelable) event.preventDefault()
}

function swipeEnd(event) {
  const point = event.changedTouches[0]
  updateSwipe(point, event.timeStamp)
  if (!swipe.value) return cancelSwipe()
  if (event.cancelable) event.preventDefault()

  const sample = touch.samples[0]
  const elapsed = sample ? event.timeStamp - sample.time : 0
  const velocity = elapsed > 0 ? (point.clientX - sample.x) / elapsed : 0
  const speed = Math.max(-2, Math.min(2, velocity)) * touch.direction
  const { progress } = swipe.value
  const wasOpen = Boolean(touch.openSide)
  const crossesMidpoint = wasOpen ? progress <= 0.5 : progress >= 0.5
  const decidedBySpeed = !crossesMidpoint && (wasOpen ? -speed : speed) > swipeFlickSpeed
  touch.openAfterSwipe = crossesMidpoint || decidedBySpeed ? !wasOpen : wasOpen

  const duration = decidedBySpeed ? swipeFlickDuration : swipeCoastDuration
  const target = touch.openAfterSwipe ? 1 : 0
  // Otherwise keep the decelerating coast before settling at the selected endpoint.
  const distance = decidedBySpeed ? target - progress : speed * duration / (2 * touch.width)
  if (reducedMotion.matches || !distance
    || (progress === 0 && distance < 0) || (progress === 1 && distance > 0)) {
    return finishSwipe()
  }

  const start = performance.now()
  function coast(now) {
    if (!mobile.matches || !email.value || modal.value) return cancelSwipe()
    const fraction = Math.max(0, Math.min(1, (now - start) / duration))
    if (decidedBySpeed) {
      if (fraction === 1) {
        showSwipe(target)
        // Render the endpoint with transitions disabled before restoring the resting state.
        swipeFrame = requestAnimationFrame(finishSwipe)
      } else {
        showSwipe(progress + distance * fraction)
        swipeFrame = requestAnimationFrame(coast)
      }
      return
    }

    showSwipe(progress + distance * fraction * (2 - fraction))
    if (fraction === 1 || (distance < 0 ? swipe.value.progress === 0 : swipe.value.progress === 1)) {
      finishSwipe()
    } else {
      swipeFrame = requestAnimationFrame(coast)
    }
  }
  swipeFrame = requestAnimationFrame(coast)
}

function finishSwipe() {
  const { side, openAfterSwipe: open } = touch
  left.value = side === 'left' && open
  right.value = side === 'right' && open
  cancelSwipe()
}

function cancelSwipe() {
  if (swipeFrame !== null) cancelAnimationFrame(swipeFrame)
  swipeFrame = null
  touch = null
  swipe.value = null
}

function resize(event, side) {
  if (!event.isPrimary || event.button !== 0) return
  const handle = event.currentTarget
  const sidebar = side === 'left' ? leftDrawer : rightDrawer
  const width = side === 'left' ? leftWidth : rightWidth
  const initialWidth = sidebar.value.getBoundingClientRect().width
  const direction = side === 'left' ? 1 : -1
  const maximum = innerWidth * (matchMedia('(max-width: 700px)').matches ? 0.86 : right.value ? 0.4 : 0.5)
  handle.setPointerCapture(event.pointerId)
  handle.onpointermove = move => {
    width.value = Math.min(maximum, Math.max(180, initialWidth + direction * (move.clientX - event.clientX)))
  }
  handle.onlostpointercapture = () => { handle.onpointermove = null }
}

onMounted(() => {
  window.addEventListener('popstate', syncRoute)
  initialize()
})
onUnmounted(() => {
  window.removeEventListener('popstate', syncRoute)
  cancelSwipe()
  source?.close()
})
</script>

<template>
  <main v-if="!ready || !email" class="login">
    <h1>AckChat</h1>
    <form v-if="ready" @submit.prevent="login">
      <label>メールアドレス <input v-model="credentials.email" type="email" autocomplete="username" required></label>
      <label>パスワード <input v-model="credentials.password" type="password" autocomplete="current-password" required></label>
      <button :disabled="pending">ログイン</button>
      <p v-if="error" class="error" role="alert">{{ error }}</p>
    </form>
  </main>
  <div v-else class="workspace" :class="{ 'has-tree': right }"
    :style="{ '--library-width': leftWidth === null ? null : `${leftWidth}px`, '--tree-width': rightWidth === null ? null : `${rightWidth}px` }"
    @click="context = null" @keydown.esc="context = null" @touchstart.passive="swipeStart"
    @touchmove="swipeMove" @touchend="swipeEnd" @touchcancel="cancelSwipe">
    <button v-if="left || right || swipe" class="drawer-backdrop"
      :style="{ opacity: swipe?.progress }" aria-label="サイドバーを閉じる" @click="left = right = false"></button>
    <aside ref="leftDrawer" class="library" :class="{ open: left, swiping: swipe?.side === 'left' }"
      :style="swipe?.side === 'left' ? { '--drawer-progress': swipe.progress } : null">
      <div class="resize-handle" aria-hidden="true" @pointerdown="resize($event, 'left')"></div>
      <header>
        <div class="bar"><h1>AckChat</h1><button class="icon-button" :aria-label="dark ? 'ライトモード' : 'ダークモード'" @click="dark = !dark"><Icon :name="dark ? 'sun' : 'moon'" /></button></div>
        <hr>
        <button class="nav-button" @click="newChat()"><Icon name="edit" /> 新規チャット</button>
        <button class="nav-button" @click="openGroupDialog"><Icon name="folder" /> 新規チャットフォルダ</button>
        <button class="nav-button" @click="modal = 'search'"><Icon name="search" /> 検索</button>
        <hr>
        <h2 id="library-heading">チャット一覧</h2>
      </header>
      <nav ref="libraryList" class="library-list" aria-labelledby="library-heading" @dragover.prevent @drop.self.prevent="drop(null)">
        <template v-for="section in librarySections" :key="section.item.id">
          <div v-for="item in [section.item, ...(collapsedGroups.has(section.item.id) ? [] : section.children)]" :key="item.id"
            class="library-row" :class="{ child: item.group_id, active: item.id === session, 'drop-target': touchTarget === item.id }"
            :data-library-item="item.id"
            :draggable="rename?.id !== item.id" @dragstart="startDrag($event, item)" @dragend="dragging = null"
            @dragover.prevent @drop.stop.prevent="dropOn($event, item)" @contextmenu.prevent="editContext($event, item)">
            <input v-if="rename?.id === item.id" v-model="rename.name" maxlength="160" class="rename-input" aria-label="名前"
              @blur="saveName(item)" @keydown.enter.prevent="saveName(item)" @keydown.esc.stop="rename = null">
             <button v-else-if="item.is_group" class="library-name" :disabled="pending"
               :aria-pressed="draftGroupId === item.id" :aria-expanded="!collapsedGroups.has(item.id)"
               @click="selectDraftGroup(item)"><Icon :name="collapsedGroups.has(item.id) ? 'folder' : 'folder-open'" /><span>{{ item.name }}</span></button>
             <button v-else class="library-name" @click="navigateChat(item.id)"><span>{{ item.name }}</span></button>
             <button v-if="rename?.id !== item.id" class="touch-handle" :aria-label="`${item.name} をドラッグして移動`"
               draggable="false" @pointerdown.stop="touchDragStart($event, item)" @pointermove="touchDragMove"
               @pointerup="touchDragEnd" @lostpointercapture="clearTouchDrag">⠿</button>
             <button v-if="rename?.id !== item.id" class="row-menu" :aria-label="`${item.name} の操作`" @click.stop="editContext($event, item)">⋯</button>
             <button v-if="rename?.id !== item.id" class="row-menu" :aria-label="`${item.name} のピン留め`"
               :aria-pressed="item.pinned" :title="item.pinned ? 'ピン留めを外す' : 'ピン留め'" @click="togglePin(item)">
               <Icon name="pin" :solid="item.pinned" />
             </button>
          </div>
          <p v-if="section.item.is_group && !section.children.length && !collapsedGroups.has(section.item.id)"
            class="library-empty muted">フォルダは空です</p>
        </template>
        <div class="drop-end" :class="{ 'drop-target': touchTarget === 'end' }" @dragover.prevent @drop.stop.prevent="drop(null)"></div>
      </nav>
      <footer class="bar"><span class="email" :title="email">{{ email }}</span><button class="icon-button" aria-label="設定" @click="openSettings"><Icon name="settings" /></button></footer>
    </aside>

    <main class="chat">
      <header class="chat-header">
        <button class="icon-button mobile-menu" aria-label="チャット一覧" @click="left = !left; right = false"><Icon name="menu" /></button>
        <strong>{{ title }}</strong>
        <button v-if="session" class="icon-button tree-toggle" aria-label="分岐ツリー" :aria-expanded="right" @click="right = !right; left = false"><Icon name="tree" /></button>
      </header>
      <div ref="historyElement" class="history">
        <div class="transcript">
          <article v-for="turn in path" :key="turn.id" :class="{ faint: turn.ordinal >= branchOrdinal }">
            <div :id="`user-${turn.id}`" class="user-message">
               <button v-if="turn.prompt" class="bubble" :disabled="unavailable" @click="prepare(turn)">{{ turn.prompt }}</button>
              <div v-if="versions(turn).length > 1" class="versions">
                <button aria-label="前のバージョン" :disabled="versions(turn)[0].id === turn.id" @click="version(turn, -1)">‹</button>
                {{ versions(turn).findIndex(item => item.id === turn.id) + 1 }} / {{ versions(turn).length }}
                <button aria-label="次のバージョン" :disabled="versions(turn).at(-1).id === turn.id" @click="version(turn, 1)">›</button>
              </div>
            </div>
            <div :id="`assistant-${turn.id}`" class="answer">
              <template v-for="(part, index) in answerParts(turn)" :key="index">
                <MessageMarkdown v-if="part.text" :text="part.text" :running="turn.state === 'running'" />
                <details v-if="part.call?.expansion != null" class="tool-call muted">
                  <summary>
                    {{ part.call.label }}{{ part.call.detail ? ` ${part.call.detail}` : '' }}
                    <span v-if="part.call.error != null" class="error tool-error">エラー: {{ part.call.error }}</span>
                  </summary>
                  <pre>{{ part.call.expansion }}</pre>
                </details>
                <p v-else-if="part.call" class="tool-call muted">
                  {{ part.call.label }}{{ part.call.detail ? ` ${part.call.detail}` : '' }}
                  <span v-if="part.call.error != null" class="error tool-error">エラー: {{ part.call.error }}</span>
                </p>
              </template>
              <div v-if="turn.state === 'running'" class="typing" role="status" aria-label="回答生成中"><span>・</span><span>・</span><span>・</span></div>
              <p v-if="turn.error" class="error" role="alert">{{ turn.error }}</p>
              <ul v-if="turn.files?.length" class="answer-files" aria-label="保存されたファイル">
                <li v-for="file in turn.files" :key="file.id">
                  <a :href="`/api/files/${file.id}`" :download="file.name">
                    <Icon :name="fileIcon(file.name)" />
                    <span><span class="file-name">{{ file.name }}</span><small class="muted">{{ fileSize(file.size) }}</small></span>
                  </a>
                </li>
              </ul>
              <div class="metadata">
                <Icon name="pen-nib" />
                <span class="metadata-name" :title="turn.agent.name">{{ turn.agent.name }}</span>
                 <span class="metadata-name" :title="turn.model">{{ turn.model_display_name ?? turn.model }}</span>
                 <span>{{ turn.effort === 'default' ? 'Default' : turn.effort }}</span>
                 <span v-if="turn.elapsed_ms !== null">{{ (turn.elapsed_ms / 1000).toFixed(1) }}秒</span>
                 <button @click="detail = turn; modal = 'detail'">詳細</button>
              </div>
            </div>
          </article>
        </div>
      </div>
      <div class="compose-area">
        <p v-if="error" class="error" role="alert">{{ error }}</p>
        <p v-if="!agent || !model" class="muted">設定で API エージェントとモデル接続を追加すると送信できます。</p>
        <p v-if="model?.connection.kind === 'openai_oauth'" class="muted">
          ChatGPT プランを使用 · <a href="https://chatgpt.com/settings/usage" target="_blank" rel="noopener noreferrer">利用状況を管理</a>
        </p>
        <form class="composer" :class="{ disabled: unavailable && !running }" @submit.prevent="send">
          <div class="compose-top">
            <span class="compose-setting" :class="{ muted: !currentGroup }"><Icon name="folder" />{{ currentGroup?.name ?? 'グループなし' }}</span>
            <label class="compose-setting"><Icon name="archive" />{{ accessLabel }}
              <select v-model="access" :disabled="unavailable">
                 <option v-for="(name, value) in accessNames" :key="value" :value="value" :disabled="!availableAccess.includes(value)">{{ name }}</option>
              </select>
            </label>
            <button v-if="branch" type="button" class="branch-cancel" @click="branch = null">キャンセル</button>
          </div>
          <div class="compose-message">
            <span v-if="ctrl" class="muted shortcut">+Enterで送信</span>
            <textarea ref="composer" v-model="draft" :disabled="unavailable" rows="3" maxlength="32000" aria-label="メッセージ" placeholder="メッセージを入力..."
              @keydown="ctrl = $event.ctrlKey" @keyup="ctrl = $event.ctrlKey" @blur="ctrl = false"
              @keydown.ctrl.enter.exact="!$event.isComposing && ($event.preventDefault(), send())"></textarea>
          </div>
          <div class="compose-controls">
            <div class="compose-options" @scroll="closeEffortMenu">
              <button type="button" :disabled="running || pending || !agent" @click="filter = ''; modal = 'agent'">{{ agent?.name ?? 'エージェント' }} <Icon name="down" /></button>
              <button type="button" :disabled="running || pending || !agent" @click="openModelPicker">{{ model?.name ?? 'モデル' }} <Icon name="down" /></button>
              <button type="button" :disabled="unavailable" popovertarget="effort-menu" @click="positionEffortMenu">
                {{ effort === 'default' ? 'Default' : effort }} <Icon name="down" />
              </button>
            </div>
            <button v-if="activeTurn" type="button" class="icon-button send" :disabled="stopping === activeTurn.id"
              aria-label="応答を停止" @click="stopResponse"><Icon name="stop" /></button>
            <button v-else type="submit" class="icon-button send" :disabled="unavailable || !draft.trim()" aria-label="送信"><Icon name="send" /></button>
          </div>
          <div id="effort-menu" ref="effortMenu" class="effort" popover aria-label="エフォート">
            <button v-for="value in efforts" :key="value" type="button" :disabled="unavailable" :aria-pressed="value === effort"
              @click="effort = value; closeEffortMenu()">{{ value === 'default' ? 'Default' : value }}</button>
          </div>
        </form>
      </div>
    </main>

    <aside ref="rightDrawer" class="tree-sidebar" :class="{ open: right, swiping: swipe?.side === 'right' }"
      :style="swipe?.side === 'right' ? { '--drawer-progress': swipe.progress } : null">
      <div class="resize-handle" aria-hidden="true" @pointerdown="resize($event, 'right')"></div>
      <header class="bar">
        <strong>分岐ツリー</strong>
        <button v-if="expanded" class="tree-count" @click="expanded = null">分岐一覧を閉じる</button>
        <button class="icon-button" aria-label="ツリーを閉じる" @click="right = false">×</button>
      </header>
      <nav class="tree-list" aria-label="分岐">
        <button v-if="sidebarPath.length && rootVersions.length > 1" class="tree-count"
          :aria-expanded="expanded === sidebarPath[0].id" @click="toggleBranches(sidebarPath[0])">先頭の分岐 (+他{{ rootVersions.length - 1 }}件)</button>
        <template v-for="(turn, index) in sidebarPath" :key="turn.id">
          <div v-if="expanded !== turn.id" class="tree-row">
            <span class="tree-rail" aria-hidden="true"></span>
            <button class="tree-text" :title="turn.prompt || turn.answer" @click="linkTurn(turn)">{{ turn.prompt || turn.answer }}</button>
            <button v-if="sidebarPath[index + 1] && tree.children.get(turn.id).length > 1" class="tree-count"
              :aria-expanded="expanded === sidebarPath[index + 1].id"
              @click="toggleBranches(sidebarPath[index + 1])">+他{{ tree.children.get(turn.id).length - 1 }}件の分岐</button>
          </div>
          <div v-else class="tree-branches" :class="{ root: turn.parent_id === null }">
            <div v-for="alternative in versions(turn)" :key="alternative.id" class="tree-row alternative"
              :aria-current="alternative.id === turn.id ? 'true' : null">
              <span class="tree-rail" aria-hidden="true"></span>
              <button class="tree-text" :title="alternative.prompt || alternative.answer"
                @click="selectTurn(alternative, { keepExpanded: alternative.id !== turn.id })">{{ alternative.prompt || alternative.answer }}</button>
              <button class="tree-count"
                @click="selectTurn(alternative, { longest: true })">以降{{ tree.longest.get(alternative.id).length }}件の会話</button>
            </div>
          </div>
        </template>
      </nav>
    </aside>

    <div v-if="context" class="context" :style="{ left: `${context.x}px`, top: `${context.y}px` }" @click.stop>
      <button @click="togglePin(context.item)">{{ context.item.pinned ? 'ピン留めを外す' : 'ピン留め' }}</button>
      <button @click="beginRename(context.item)">名前を変更</button><button @click="removeItem(context.item)">削除</button>
    </div>
    <Modal v-if="modal" :key="modal" :title="{ settings: '設定', search: '検索', detail: '応答の詳細', agent: 'エージェントを選択', model: 'モデルを選択', 'create-group': '新規チャットフォルダの作成' }[modal]"
      @close="closeModal">
       <Settings v-if="modal === 'settings'" v-model:data-operation="dataOperation"
         :email="email" :agents="settings.agents" :connections="settings.connections"
         :chatgpt-origin="settings.chatgpt_origin"
         :configured-search="settings.web_search_providers" :section="settingsSection"
         :reload="reloadSettings" :reload-library="reloadLibrary" @section="changeSettings" @account="email = $event" @logout="clearAccount" />
      <Search v-else-if="modal === 'search'" @select="selectSearchHit" />
      <form v-else-if="modal === 'create-group'" class="group-form" @submit.prevent="createGroup">
        <input v-model="groupName" type="text" autofocus placeholder="フォルダ名..." aria-label="フォルダ名"
          :readonly="creatingGroup">
        <p v-if="groupError" class="error" role="alert">{{ groupError }}</p>
        <div class="settings-actions">
          <button type="submit" :disabled="!groupName.trim() || creatingGroup">OK</button>
          <button type="button" class="danger" :disabled="creatingGroup" @click="closeModal">キャンセル</button>
        </div>
      </form>
      <template v-else-if="modal === 'detail'">
        <dl>
          <dt>エージェント応答日時</dt>
          <dd>{{ detail.responded_at ? new Date(detail.responded_at).toLocaleString('ja-JP') : '—' }}</dd>
          <dt>応答エージェント名</dt><dd>{{ detail.agent.name }}</dd>
          <dt>応答モデル名</dt><dd>{{ detail.model_display_name ?? detail.model }}</dd>
          <dt>エフォート設定</dt><dd>{{ detail.effort === 'default' ? 'Default' : detail.effort }}</dd>
          <dt>{{ accessLabel }}</dt><dd>{{ accessNames[detail.access ?? 'none'] }}</dd>
        </dl>
        <h3>応答時点のエージェント定義</h3>
        <dl>
          <dt>表示名</dt><dd>{{ detail.agent.name }}</dd>
          <dt>バックエンド</dt><dd>{{ detail.agent.backend }}</dd>
          <dt>システムプロンプト</dt><dd class="message-text">{{ detail.agent.system_prompt || '—' }}</dd>
          <dt>現在時刻の取得</dt><dd>{{ detail.agent.time_info ? '有効' : '無効' }}</dd>
          <dt>モデル情報の取得</dt><dd>{{ detail.agent.model_info ? '有効' : '無効' }}</dd>
          <dt>Python実行</dt><dd>{{ detail.agent.python_enabled ? '有効' : '無効' }}</dd>
          <dt>Web検索</dt><dd>{{ detail.agent.web_search_enabled ? detail.agent.web_search_provider : '無効' }}</dd>
        </dl>
      </template>
      <template v-else>
        <label class="picker-search"><Icon name="search" /><input v-model="filter" autofocus placeholder="検索..." aria-label="絞り込み"></label>
        <p v-if="modal === 'model' && loadingModels" class="muted" role="status">モデル一覧を取得中です。</p>
        <template v-else>
          <template v-if="!filter && recentChoices.length">
            <h3>最近使用した{{ modal === 'agent' ? 'エージェント' : 'モデル' }}</h3>
            <button v-for="item in recentChoices" :key="item.id" class="picker-item" @click="choose(item)">
              {{ item.name }}
              <small v-if="item.connection" class="picker-model-id"><template v-if="item.modelId !== item.name">{{ item.modelId }} · </template>{{ modelConnectionName(item.connection) }}</small>
            </button>
            <hr>
          </template>
          <template v-if="modal === 'agent'">
            <button v-for="item in shownAgents" :key="item.id" class="picker-item" @click="choose(item)">{{ item.name }}</button>
            <p v-if="!shownAgents.length" class="muted">利用できる項目がありません。</p>
          </template>
          <template v-else>
            <section v-for="connection in shownModelConnections" :key="connection.id" class="picker-connection">
              <h3>{{ connection.name }}</h3>
              <button v-for="item in connection.models" :key="item.id" class="picker-item" @click="choose(item)">
                {{ item.name }}
                 <small v-if="item.modelId !== item.name" class="picker-model-id">{{ item.modelId }}</small>
              </button>
            </section>
            <p v-if="!shownModelConnections.length" class="muted">利用できる項目がありません。</p>
          </template>
        </template>
      </template>
    </Modal>
  </div>
</template>
