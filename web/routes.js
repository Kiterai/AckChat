export const settingsSections = {
  agents: 'エージェント定義',
  'model-provider': 'モデル接続設定',
  'cli-agents': 'エージェント接続設定',
  'web-search': 'Web検索サービス接続設定',
  data: 'データ',
  account: 'アカウント',
}

const uuid = '[0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12}'
const chatRoute = new RegExp(`^/chat/(${uuid})(?:/(${uuid}))?$`, 'i')

export function readChatRoute(address) {
  const [pathname, hash] = address.split('#')
  const match = pathname.match(chatRoute)
  if (!match) return null
  return { id: match[1].toLowerCase(), target: match[2]?.toLowerCase(), role: hash === 'assistant' ? 'assistant' : 'user' }
}

export function chatUrl(session, turn, role) {
  if (!session) return '/'
  if (!turn) return `/chat/${session}`
  return `/chat/${session}/${turn}${role === 'assistant' ? '#assistant' : ''}`
}
