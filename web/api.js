export class ApiError extends Error {
  constructor(status, message) {
    super(message)
    this.status = status
  }
}

export async function request(path, method = 'GET', body, signal) {
  const headers = { 'X-AckChat': '1' }
  if (body !== undefined) headers['Content-Type'] = 'application/json'
  const response = await fetch(`/api${path}`, {
    method, headers, body: body instanceof Blob ? body : JSON.stringify(body), signal,
  })
  if (!response.ok) {
    const result = response.headers.get('content-type')?.includes('application/json')
      ? await response.json() : null
    throw new ApiError(response.status, result?.error ?? `処理に失敗しました (HTTP ${response.status})`)
  }
  return response
}

export async function api(path, method, body, signal) {
  const response = await request(path, method, body, signal)
  return response.headers.get('content-type')?.includes('application/json') ? response.json() : null
}
