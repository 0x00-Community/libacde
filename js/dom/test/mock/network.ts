export const BLOCKED = "the request was blocked by the runtime's network policy"

export const NETWORK_MODEL = `(() => {
  const BLOCKED = ${JSON.stringify(BLOCKED)}
  const FORBIDDEN = new Set(['accept-charset', 'accept-encoding', 'access-control-request-headers', 'access-control-request-method', 'connection', 'content-length', 'cookie', 'cookie2', 'date', 'dnt', 'expect', 'host', 'keep-alive', 'origin', 'referer', 'set-cookie', 'te', 'trailer', 'transfer-encoding', 'upgrade', 'via'])
  const SAFE = new Set(['cache-control', 'content-language', 'content-length', 'content-type', 'expires', 'last-modified', 'pragma'])
  const SIMPLE_TYPES = new Set(['application/x-www-form-urlencoded', 'multipart/form-data', 'text/plain'])
  const BODY = new Set(['content-type', 'content-encoding', 'content-language', 'content-location', 'content-length'])
  const value = (headers, name) => { const v = headers.filter(([n]) => n.toLowerCase() === name).map(([, v]) => v); return v.length ? v.join(', ') : null }
  const list = (headers, name) => (value(headers, name) ?? '').split(',').map((s) => s.trim()).filter(Boolean)
  const safelisted = ([name, v]) => {
    const lower = name.toLowerCase()
    if (lower === 'user-agent') return true
    if (lower === 'accept') return true
    if (lower === 'accept-language' || lower === 'content-language') return /^[0-9A-Za-z *,\\-.;=]*$/.test(v)
    if (lower === 'content-type') return SIMPLE_TYPES.has(v.split(';')[0].trim().toLowerCase())
    return false
  }
  const simple = (method) => method === 'GET' || method === 'HEAD' || method === 'POST'
  const cors = (headers, origin, credentials) => {
    const allow = value(headers, 'access-control-allow-origin')
    if (allow === null) return false
    if (allow === '*') return !credentials
    return allow === origin && (!credentials || value(headers, 'access-control-allow-credentials') === 'true')
  }
  const preflightOk = (headers, method, names, credentials) => {
    const methods = list(headers, 'access-control-allow-methods')
    if (!simple(method) && !methods.includes(method) && !(methods.includes('*') && !credentials)) return false
    const allowed = new Set(list(headers, 'access-control-allow-headers').map((n) => n.toLowerCase()))
    return names.every((n) => allowed.has(n) || (allowed.has('*') && !credentials && n !== 'authorization'))
  }
  const exposed = (headers, credentials) => {
    const expose = new Set(list(headers, 'access-control-expose-headers').map((n) => n.toLowerCase()))
    const all = expose.has('*') && !credentials
    return headers.filter(([n]) => { const l = n.toLowerCase(); return !/^set-cookie2?$/.test(l) && (all || SAFE.has(l) || expose.has(l)) })
  }
  const sealed = globalThis.__sealed = { next: 0, bodies: new Map(), hold(bytes) { this.bodies.set(++this.next, bytes); return this.next }, take(handle) { const bytes = this.bodies.get(handle) ?? null; this.bodies.delete(handle); return bytes } }
  const essence = (headers) => (value(headers, 'content-type') ?? '').split(';')[0].trim().toLowerCase()
  const orbBlocked = (type) => ['text/html', 'application/json', 'text/json', 'application/xml', 'text/xml', 'application/pdf', 'application/zip', 'text/csv'].includes(type) || /\\+(json|xml)$/.test(type)
  const bytesOf = (chunks) => {
    const parts = (chunks ?? []).map((chunk) => typeof chunk === 'string' ? new TextEncoder().encode(chunk) : chunk)
    const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0))
    let at = 0
    for (const part of parts) { out.set(part, at); at += part.length }
    return out
  }
  const opaque = (answer, destination, deliver) => {
    const type = essence(answer.headers)
    const ok = answer.status >= 200 && answer.status <= 299
    if (orbBlocked(type)) return deliver({ type: 'error', message: BLOCKED })
    const media = destination === 'audio' || destination === 'video'
    if ((destination === 'style' || destination === 'script' || media) && !ok) return deliver({ type: 'error', message: BLOCKED })
    if (/^(audio|video)\\//.test(type) && !media) return deliver({ type: 'error', message: BLOCKED })
    if (destination === 'style' && type !== 'text/css') return deliver({ type: 'error', message: BLOCKED })
    deliver({ type: 'head', status: 0, statusText: '', headers: [], url: '', redirected: false, tainting: 'opaque' })
    if (destination === 'image' || destination === 'style' || destination === 'script' || media) deliver({ type: 'sealed', handle: sealed.hold(bytesOf(answer.chunks)) })
    return deliver({ type: 'end' })
  }
  globalThis.__runtimeNetwork = (given, method, pageHeaders, body, options, server, deliver) => {
    const origin = 'http://acde.local'
    let url = new URL(given)
    let headers = pageHeaders.filter(([n]) => !FORBIDDEN.has(n.toLowerCase()) && !/^(proxy|sec)-/i.test(n))
    let tainted = !!options?.tainted
    const mode = options?.mode === 'script' ? 'no-cors' : options?.mode ?? 'cors'
    const credentials = options?.credentials === 'include'
    let redirects = 0
    for (;;) {
      if (url.origin === origin) return deliver({ type: 'error', message: BLOCKED })
      if (mode === 'same-origin') return deliver({ type: 'error', message: BLOCKED })
      const tainting = mode === 'no-cors' ? 'opaque' : 'cors'
      const names = [...new Set(headers.filter((h) => !safelisted(h)).map(([n]) => n.toLowerCase()))].sort()
      if (tainting === 'opaque' && !(simple(method) && !names.length)) return deliver({ type: 'error', message: BLOCKED })
      const sentOrigin = tainted ? 'null' : origin
      const sent = [...headers]
      if (tainting === 'cors' || (method !== 'GET' && method !== 'HEAD')) sent.push(['origin', sentOrigin])
      sent.push(['referer', origin + '/'])
      if (tainting === 'cors' && (!simple(method) || names.length)) {
        const asked = [['accept', '*/*'], ['origin', sentOrigin], ['access-control-request-method', method]]
        if (names.length) asked.push(['access-control-request-headers', names.join(',')])
        const answer = server(url.href, 'OPTIONS', asked, null)
        if (!answer || answer.status < 200 || answer.status > 299 || !cors(answer.headers, sentOrigin, credentials) || !preflightOk(answer.headers, method, names, credentials)) {
          return deliver({ type: 'error', message: BLOCKED })
        }
      }
      const answer = server(url.href, method, sent, body)
      if (!answer) return deliver({ type: 'error', message: 'connect: refused' })
      if (tainting === 'cors' && !cors(answer.headers, sentOrigin, credentials)) return deliver({ type: 'error', message: BLOCKED })
      const location = [301, 302, 303, 307, 308].includes(answer.status) ? value(answer.headers, 'location') : null
      if (location !== null) {
        if (options?.redirect === 'error') return deliver({ type: 'error', message: BLOCKED })
        if (options?.redirect === 'manual') {
          deliver({ type: 'head', status: 0, statusText: '', headers: [], url: url.href, redirected: redirects > 0, tainting: 'opaqueredirect' })
          return deliver({ type: 'end' })
        }
        if (++redirects > 20) return deliver({ type: 'error', message: 'too many redirects' })
        const next = new URL(location, url)
        if (next.origin !== url.origin && url.origin !== origin) tainted = true
        if ((answer.status === 303 && method !== 'HEAD') || ((answer.status === 301 || answer.status === 302) && method === 'POST')) {
          method = 'GET'
          body = null
          headers = headers.filter(([n]) => !BODY.has(n.toLowerCase()))
        }
        url = next
        continue
      }
      if (tainting === 'opaque') return opaque(answer, options?.destination ?? '', deliver)
      const shown = tainting === 'cors' ? exposed(answer.headers, credentials) : answer.headers.filter(([n]) => n.toLowerCase() === 'content-type')
      deliver({ type: 'head', status: answer.status, statusText: answer.status === 200 ? 'OK' : 'X', headers: shown, url: url.href, redirected: redirects > 0, tainting })
      for (const chunk of answer.chunks ?? []) deliver({ type: 'chunk', data: typeof chunk === 'string' ? new TextEncoder().encode(chunk) : chunk })
      return deliver({ type: 'end' })
    }
  }
})()`
