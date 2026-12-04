export class ApiError extends Error {
  constructor(status, message) {
    super(message)
    this.status = status
  }
}

export async function api(path, method = 'GET', body, signal) {
  const headers = { 'X-AckChat': '1' }
  if (body !== undefined) headers['Content-Type'] = 'application/json'
  const response = await fetch(`/api${path}`, {
    method, headers, body: body === undefined ? undefined : JSON.stringify(body), signal,
  })
  const result = response.headers.get('content-type')?.includes('application/json')
    ? await response.json() : null
  if (!response.ok) {
    throw new ApiError(response.status, result?.error ?? `処理に失敗しました (HTTP ${response.status})`)
  }
  return result
}
