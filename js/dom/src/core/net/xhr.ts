import { Blob, blobRead } from '../blob'
import type { Header, Target } from '../backend'
import { mocked, Tracked, type MockReply } from '../observe'
import { concat, TextDecoder, wholeBuffer } from '../encoding'
import { defineHandlers, Event, EventTarget, fire, ProgressEvent } from '../event'
import { DOMException } from '../exception'
import { constants, getters, host, tag } from '../host'
import { URL } from '../url'
import { Headers } from './headers'
import { type BodyInit, NULL_BODY, assetHead, backendFailed, exchange, exchangeSync, extractBody, headerOf, net, onDemandObject, route, unreachable, uploadOf, uploadSize } from './index'

export class XMLHttpRequestEventTarget extends EventTarget {}
defineHandlers(XMLHttpRequestEventTarget.prototype, ['loadstart', 'progress', 'abort', 'error', 'load', 'timeout', 'loadend'])
tag(XMLHttpRequestEventTarget)

export class XMLHttpRequestUpload extends XMLHttpRequestEventTarget {}

const UPLOAD_PROGRESS_EVERY = 50
tag(XMLHttpRequestUpload)

export class XMLHttpRequest extends XMLHttpRequestEventTarget {
  readyState = 0
  status = 0
  statusText = ''
  responseType = ''
  responseURL = ''
  timeout = 0
  withCredentials = false
  readonly upload = new XMLHttpRequestUpload()
  #method = 'GET'
  #url = ''
  #async = true
  #chunks: Uint8Array[] = []
  #bytes: Uint8Array | null = null
  #joinedHere: Uint8Array | null = null
  #response: { type: string; bytes: Uint8Array; value: unknown } | null = null
  #type = ''
  #responseHeaders: Header[] | null = null
  #headers = new Headers()
  #sent = 0
  #stop: (() => void) | null = null
  #uploading: { total: number; loaded: number; fired: number } | null = null

  open(method: string, url: string, async = true): void {
    this.#stop?.()
    this.#stop = null
    this.#sent++
    this.#uploading = null
    this.#method = String(method).toUpperCase()
    this.#url = new URL(String(url), net.base()).href
    this.#async = async !== false
    this.#bytes = null
    this.#chunks = []
    this.#joinedHere = null
    this.#response = null
    this.#responseHeaders = null
    this.#headers = new Headers()
    this.status = 0
    this.statusText = ''
    this.#state(1)
  }

  setRequestHeader(name: string, value: string): void {
    if (this.readyState !== 1) {
      throw new DOMException("Failed to execute 'setRequestHeader' on 'XMLHttpRequest': The object's state must be OPENED.", 'InvalidStateError')
    }
    this.#headers.append(name, value)
  }

  #uploadStart(total: number): void {
    this.#uploading = { total, loaded: 0, fired: -Infinity }
    fire(this.upload, new ProgressEvent('loadstart', { lengthComputable: true, loaded: 0, total }))
  }

  #uploadLocal(body: BodyInit | undefined): void {
    if (body === undefined || body === null || this.#method === 'GET' || this.#method === 'HEAD') return
    this.#uploadStart(uploadSize(uploadOf(extractBody(body))) ?? 0)
  }

  #uploadSent(loaded: number, done: boolean): void {
    const up = this.#uploading
    if (!up) return
    up.loaded = loaded
    if (done) {
      if (!up.total) return
      this.#uploading = null
      const sizes = { lengthComputable: true, loaded, total: up.total }
      for (const type of ['progress', 'load', 'loadend']) fire(this.upload, new ProgressEvent(type, sizes))
      return
    }
    const now = host.now()
    if (loaded >= up.total || now - up.fired < UPLOAD_PROGRESS_EVERY) return
    up.fired = now
    fire(this.upload, new ProgressEvent('progress', { lengthComputable: true, loaded, total: up.total }))
  }

  #uploadFailed(event: 'abort' | 'error' | 'timeout'): void {
    const up = this.#uploading
    if (!up) return
    this.#uploading = null
    const sizes = up.loaded ? { lengthComputable: true, loaded: up.loaded, total: up.total } : {}
    fire(this.upload, new ProgressEvent(event, sizes))
    fire(this.upload, new ProgressEvent('loadend', sizes))
  }

  #state(state: number): void {
    this.readyState = state
    fire(this, new Event('readystatechange'))
  }

  send(body?: BodyInit): void {
    if (this.readyState !== 1) throw new DOMException("Failed to execute 'send' on 'XMLHttpRequest': The object's state must be OPENED.", 'InvalidStateError')
    const token = ++this.#sent
    const mock = mocked('xhr', this.#method, this.#url)
    if (mock) return this.#mocked(mock, token, body)
    const routed = route(this.#url, this.#method)
    if (routed && 'target' in routed) {
      if (!this.#async) return this.#backendSync(routed.target, body)
      fire(this, new ProgressEvent('loadstart'))
      return this.#backend(routed.target, token, body)
    }
    const tracked = Tracked.start('xhr', this.#method, this.#url, 0, false, this.#headers)
    const finish = (found: { bytes: Uint8Array; type: string; moved?: string } | null | undefined = routed && !routed.crossOrigin ? routed.asset : null) => {
      if (token !== this.#sent) return tracked?.error('aborted')
      if (!found) {
        tracked?.error(unreachable(this.#url))
        this.#state(4)
        if (!this.#async) throw new DOMException(`Failed to execute 'send' on 'XMLHttpRequest': Failed to load '${this.#url}'.`, 'NetworkError')
        this.#uploadFailed('error')
        fire(this, new ProgressEvent('error'))
        fire(this, new ProgressEvent('loadend'))
        return
      }
      tracked?.response(200, 'OK', assetHead(found))
      tracked?.received(found.bytes.length, found.bytes)
      tracked?.end(found.bytes.length)
      if (this.#uploading) this.#uploadSent(this.#uploading.total, true)
      this.#bytes = found.bytes
      this.#type = found.type
      this.#responseHeaders = assetHead(found)
      this.status = 200
      this.statusText = 'OK'
      this.responseURL = found.moved ?? this.#url
      this.#state(2)
      this.#state(3)
      this.#state(4)
      const total = found.bytes.length
      fire(this, new ProgressEvent('load', { lengthComputable: true, loaded: total, total }))
      fire(this, new ProgressEvent('loadend', { lengthComputable: true, loaded: total, total }))
    }
    if (!this.#async) return finish()
    fire(this, new ProgressEvent('loadstart'))
    this.#uploadLocal(body)
    const onDemand = onDemandObject(this.#url)
    if (onDemand) return void blobRead(onDemand).then((bytes) => finish({ bytes, type: onDemand.type }), () => finish(null))
    host.setTimer(0, () => finish())
  }

  #mocked(mock: MockReply, token: number, sent: BodyInit | undefined): void {
    const tracked = Tracked.start('xhr', this.#method, this.#url, 0, true, this.#headers)
    const finish = () => {
      if (token !== this.#sent) return tracked?.error('aborted')
      if ('error' in mock) {
        tracked?.error(mock.error)
        this.#state(4)
        if (!this.#async) throw new DOMException(`Failed to execute 'send' on 'XMLHttpRequest': Failed to load '${this.#url}'.`, 'NetworkError')
        this.#uploadFailed('error')
        fire(this, new ProgressEvent('error'))
        fire(this, new ProgressEvent('loadend'))
        return
      }
      const body = this.#method === 'HEAD' || NULL_BODY.has(mock.status) ? new Uint8Array(0) : mock.body
      tracked?.response(mock.status, mock.statusText, mock.headers)
      tracked?.received(body.length, body)
      tracked?.end(body.length)
      if (this.#uploading) this.#uploadSent(this.#uploading.total, true)
      this.#bytes = body
      this.#responseHeaders = mock.headers.map(([name, value]) => [name, value] as Header)
      this.#type = headerOf(this.#responseHeaders, 'content-type') ?? ''
      this.status = mock.status
      this.statusText = mock.statusText
      this.responseURL = this.#url
      this.#state(2)
      this.#state(3)
      this.#state(4)
      const total = body.length
      fire(this, new ProgressEvent('load', { lengthComputable: true, loaded: total, total }))
      fire(this, new ProgressEvent('loadend', { lengthComputable: true, loaded: total, total }))
    }
    if (!this.#async) return finish()
    fire(this, new ProgressEvent('loadstart'))
    this.#uploadLocal(sent)
    host.setTimer(0, finish)
  }

  #backend(target: Target, token: number, init: BodyInit): void {
    const extracted = this.#method === 'GET' || this.#method === 'HEAD' ? null : extractBody(init)
    if (extracted?.type && !this.#headers.has('content-type')) this.#headers.set('content-type', extracted.type)
    const body = extracted && uploadOf(extracted)
    if (body) this.#uploadStart(uploadSize(body) ?? 0)
    const live = () => token === this.#sent
    let loaded = 0
    let total = 0
    const finish = (event: 'load' | 'error' | 'timeout', message = 'the request failed'): void => {
      this.#stop = null
      this.#bytes = this.#joined()
      if (event !== 'load') {
        this.status = 0
        this.statusText = ''
        this.#responseHeaders = null
        this.#bytes = null
        if (event === 'error') backendFailed(this.#method, this.#url, message)
      }
      this.#state(4)
      if (event !== 'load') this.#uploadFailed(event)
      const sizes = { lengthComputable: total > 0, loaded, total }
      fire(this, new ProgressEvent(event, sizes))
      fire(this, new ProgressEvent('loadend', sizes))
    }
    const start = (): void => {
      if (!live()) return
      const credentials = this.withCredentials ? 'include' : 'same-origin'
      const request = { url: this.#url, method: this.#method, headers: this.#headers, body, redirect: 'follow' as const, credentials }
      this.#stop = exchange(target, { ...request, mode: 'cors' as const }, {
        head: (head) => {
          if (!live()) return
          this.status = head.status
          this.statusText = head.statusText
          this.responseURL = head.url
          this.#responseHeaders = head.headers
          this.#type = headerOf(head.headers, 'content-type') ?? ''
          total = Number(headerOf(head.headers, 'content-length') ?? 0) || 0
          this.#state(2)
        },
        chunk: (data) => {
          if (!live()) return
          this.#chunks.push(data)
          this.#bytes = null
          loaded += data.length
          this.#state(3)
          fire(this, new ProgressEvent('progress', { lengthComputable: total > 0, loaded, total }))
        },
        end: () => {
          if (live()) finish('load')
        },
        error: (message) => {
          if (live()) finish('error', message)
        },
        sent: (bytes, done) => {
          if (live()) this.#uploadSent(bytes, done)
        },
      }, 'xhr')
      if (this.timeout > 0) {
        host.setTimer(this.timeout, () => {
          if (!live() || this.readyState === 4) return
          this.#stop?.()
          finish('timeout')
        })
      }
    }
    start()
  }

  #backendSync(target: Target, init: BodyInit): void {
    const fail = (why: string): never => {
      this.status = 0
      this.statusText = ''
      this.#responseHeaders = null
      this.#bytes = null
      this.#state(4)
      backendFailed(this.#method, this.#url, why)
      throw new DOMException(`Failed to execute 'send' on 'XMLHttpRequest': Failed to load '${this.#url}': ${why}`, 'NetworkError')
    }
    const { bytes, stream, blob, type } = this.#method === 'GET' || this.#method === 'HEAD' ? { bytes: null, stream: null, blob: null, type: null } : extractBody(init)
    if (stream || blob) fail('a synchronous request cannot send a stream')
    if (type && !this.#headers.has('content-type')) this.#headers.set('content-type', type)
    const credentials = this.withCredentials ? 'include' : 'same-origin'
    let answer: ReturnType<typeof exchangeSync>
    try {
      answer = exchangeSync(target, { url: this.#url, method: this.#method, headers: this.#headers, body: bytes && { bytes }, redirect: 'follow', credentials, mode: 'cors' }, 'xhr')
    } catch (error) {
      return fail(String((error as Error)?.message ?? error))
    }
    this.status = answer.head.status
    this.statusText = answer.head.statusText
    this.responseURL = answer.head.url
    this.#responseHeaders = answer.head.headers
    this.#type = headerOf(answer.head.headers, 'content-type') ?? ''
    this.#chunks = []
    this.#bytes = answer.body
    this.#state(4)
    const total = answer.body.length
    fire(this, new ProgressEvent('load', { lengthComputable: true, loaded: total, total }))
    fire(this, new ProgressEvent('loadend', { lengthComputable: true, loaded: total, total }))
  }

  #joined(): Uint8Array | null {
    if (this.#bytes) return this.#bytes
    if (!this.#chunks.length) return this.#responseHeaders ? new Uint8Array(0) : null
    if (this.#chunks.length === 1) return (this.#bytes = this.#chunks[0]!)
    const out = concat(this.#chunks)
    this.#chunks = [out]
    this.#joinedHere = out
    return (this.#bytes = out)
  }

  abort(): void {
    this.#sent++
    this.#stop?.()
    this.#stop = null
    if (this.readyState === 0 || this.readyState === 4) return void (this.#uploading = null)
    this.#state(4)
    this.#uploadFailed('abort')
    fire(this, new ProgressEvent('abort'))
    fire(this, new ProgressEvent('loadend'))
    this.readyState = 0
  }

  get responseText(): string {
    const bytes = this.#joined()
    return bytes ? new TextDecoder().decode(bytes) : ''
  }

  get response(): unknown {
    const text = this.responseType === '' || this.responseType === 'text'
    if (text && this.readyState === 3) return this.responseText
    const bytes = this.readyState === 4 ? this.#joined() : null
    if (!bytes) return text ? '' : null
    switch (this.responseType) {
      case 'json':
        try {
          return JSON.parse(this.responseText)
        } catch {
          return null
        }
      case 'arraybuffer': return this.#kept(bytes, () => (bytes === this.#joinedHere ? wholeBuffer(bytes) : bytes.slice().buffer))
      case 'blob': return this.#kept(bytes, () => new Blob([bytes], { type: this.#type }))
      case 'document': return null
      default: return this.responseText
    }
  }

  #kept(bytes: Uint8Array, make: () => unknown): unknown {
    const kept = this.#response
    if (kept && kept.bytes === bytes && kept.type === this.responseType) return kept.value
    const value = make()
    this.#response = { type: this.responseType, bytes, value }
    return value
  }

  getResponseHeader(name: string): string | null {
    if (this.readyState < 2 || !this.#responseHeaders) return null
    return headerOf(this.#responseHeaders, String(name).toLowerCase())
  }

  getAllResponseHeaders(): string {
    if (this.readyState < 2 || !this.#responseHeaders) return ''
    const names = [...new Set(this.#responseHeaders.map(([n]) => n.toLowerCase()))].sort()
    return names.map((n) => `${n}: ${headerOf(this.#responseHeaders!, n)}\r\n`).join('')
  }

  overrideMimeType(type: string): void {
    this.#type = String(type)
  }
}
getters(XMLHttpRequest.prototype, { responseXML: null })
defineHandlers(XMLHttpRequest.prototype, ['readystatechange'])
constants(XMLHttpRequest, { UNSENT: 0, OPENED: 1, HEADERS_RECEIVED: 2, LOADING: 3, DONE: 4 })
tag(XMLHttpRequest)
