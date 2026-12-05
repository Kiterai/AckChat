import { request } from './api.js'

const importLimit = 64 * 1024 * 1024
const tooLarge = () => new Error('会話のJSONデータは64 MiB以下にしてください。')

export async function downloadData() {
  const response = await request('/data/export')
  const url = URL.createObjectURL(await response.blob())
  const link = document.createElement('a')
  link.href = url
  link.download = 'ackchat.json'
  link.click()
  setTimeout(() => URL.revokeObjectURL(url), 1000)
}

export async function conversationJson(file) {
  const isZip = file.name.toLowerCase().endsWith('.zip')
  if (!isZip) {
    if (file.size > importLimit) throw tooLarge()
    return file
  }

  const { BlobReader, ZipReader } = await import('@zip.js/zip.js')
  const reader = new ZipReader(new BlobReader(file))
  const entries = []
  let declaredSize = 0
  let extractedSize = 0
  try {
    for await (const entry of reader.getEntriesGenerator()) {
      if (entry.directory || !/(^|\/)conversations(?:[-_]\d+)?\.json$/i.test(entry.filename)) continue
      declaredSize += entry.uncompressedSize
      if (declaredSize > importLimit) throw tooLarge()
      entries.push(entry)
    }
    if (!entries.length) throw new Error('ZIP内に会話のJSONファイルが見つかりません。')
    entries.sort((a, b) => a.filename.localeCompare(b.filename, 'en', { numeric: true }))
    const files = []
    for (const entry of entries) {
      const chunks = []
      await entry.getData(new WritableStream({
        write(chunk) {
          extractedSize += chunk.byteLength
          if (extractedSize > importLimit) throw tooLarge()
          chunks.push(chunk)
        },
      }), { checkSignature: true })
      files.push(new Blob(chunks))
    }
    if (files.length === 1) return files[0]
    const arrays = []
    for (const json of files) {
      const conversations = JSON.parse(await json.text())
      if (!Array.isArray(conversations)) throw new Error('会話のJSONデータの形式が無効です。')
      arrays.push(conversations)
    }
    const body = new Blob([JSON.stringify(arrays.flat())])
    if (body.size > importLimit) throw tooLarge()
    return body
  } finally {
    await reader.close()
  }
}
