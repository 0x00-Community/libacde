import { Blob, blobInMemory } from '../blob'
import { bytesOf, TextDecoder } from '../encoding'
import { G, host } from '../host'
import { isDisturbed, readAllBytes, ReadableStream, streamOfBytes } from '../streams'
import { URLSearchParams } from '../url'
import type { Headers } from './headers'

export interface FormDataLike {
  entries(): IterableIterator<[string, string | Blob]>
}

function isFormData(value: unknown): value is FormDataLike {
  return typeof value === 'object' && value !== null && Object.prototype.toString.call(value) === '[object FormData]'
}

export type BodyInit = string | ArrayBuffer | ArrayBufferView | Blob | URLSearchParams | ReadableStream<Uint8Array> | FormDataLike | null | undefined

function multipart(form: FormDataLike): { bytes: Uint8Array | null; stream: ReadableStream<Uint8Array> | null; type: string } {
  const random = new Uint8Array(12)
  host.randomBytes(random)
  const boundary = `----acdeFormBoundary${[...random].map((b) => b.toString(16).padStart(2, '0')).join('')}`
  const quote = (text: string) => text.replace(/\r/g, '%0D').replace(/\n/g, '%0A').replace(/"/g, '%22')
  const parts: (Uint8Array | Blob)[] = []
  for (const [name, value] of form.entries()) {
    let head = `--${boundary}\r\nContent-Disposition: form-data; name="${quote(name)}"`
    if (value instanceof Blob) {
      const filename = (value as Blob & { name?: string }).name ?? 'blob'
      head += `; filename="${quote(filename)}"\r\nContent-Type: ${value.type || 'application/octet-stream'}\r\n\r\n`
      parts.push(host.encodeUtf8(head), value, host.encodeUtf8('\r\n'))
    } else parts.push(host.encodeUtf8(`${head}\r\n\r\n${String(value).replace(/\r?\n|\r/g, '\r\n')}\r\n`))
  }
  parts.push(host.encodeUtf8(`--${boundary}--\r\n`))
  const whole = new Blob(parts)
  const bytes = blobInMemory(whole)
  return { bytes, stream: bytes ? null : whole.stream(), type: `multipart/form-data; boundary=${boundary}` }
}

export function extractBody(body: BodyInit): { bytes: Uint8Array | null; stream: ReadableStream<Uint8Array> | null; type: string | null } {
  if (body === null || body === undefined) return { bytes: null, stream: null, type: null }
  if (typeof body === 'string') return { bytes: host.encodeUtf8(body), stream: null, type: 'text/plain;charset=UTF-8' }
  if (body instanceof Blob) {
    const bytes = blobInMemory(body)
    return { bytes, stream: bytes ? null : body.stream(), type: body.type || null }
  }
  if (body instanceof URLSearchParams) return { bytes: host.encodeUtf8(body.toString()), stream: null, type: 'application/x-www-form-urlencoded;charset=UTF-8' }
  if (body instanceof ReadableStream) return { bytes: null, stream: body, type: null }
  if (isFormData(body)) return multipart(body)
  return { bytes: bytesOf(body as ArrayBuffer).slice(), stream: null, type: null }
}

export const SEND = Symbol('send')

export class Body {
  #bytes: Uint8Array | null
  #stream: ReadableStream<Uint8Array> | null
  #used = false

  constructor(bytes: Uint8Array | null, stream: ReadableStream<Uint8Array> | null = null) {
    this.#bytes = bytes
    this.#stream = stream
  }

  get body(): ReadableStream<Uint8Array> | null {
    if (!this.#stream && this.#bytes) {
      this.#stream = streamOfBytes(this.#bytes)
      this.#bytes = null
    }
    return this.#stream
  }
  get bodyUsed(): boolean {
    return this.#used || (!!this.#stream && isDisturbed(this.#stream))
  }

  protected bodyForClone(): { bytes: Uint8Array | null; stream: ReadableStream<Uint8Array> | null } {
    if (this.#stream) {
      const [mine, theirs] = this.#stream.tee()
      this.#stream = mine
      return { bytes: null, stream: theirs }
    }
    return { bytes: this.#bytes, stream: null }
  }

  async #consume(): Promise<Uint8Array> {
    if (this.bodyUsed) throw new TypeError('Failed to execute: body stream already read')
    const stream = this.body
    if (!stream) return new Uint8Array(0)
    if (stream.locked) throw new TypeError('Failed to execute: body stream is locked')
    this.#used = true
    return readAllBytes(stream, true)
  }

  [SEND](): Promise<Uint8Array | null> {
    if (!this.#stream && !this.#bytes) return Promise.resolve(null)
    return this.#consume()
  }

  async text(): Promise<string> {
    return new TextDecoder().decode(await this.#consume())
  }
  async json(): Promise<unknown> {
    return JSON.parse(await this.text())
  }
  async arrayBuffer(): Promise<ArrayBuffer> {
    return (await this.#consume()).slice().buffer
  }
  async bytes(): Promise<Uint8Array> {
    return (await this.#consume()).slice()
  }
  async blob(): Promise<Blob> {
    const bytes = await this.#consume()
    return new Blob([bytes], { type: (this as unknown as { headers: Headers }).headers.get('content-type') ?? '' })
  }
  async formData(): Promise<FormDataLike> {
    const type = (this as unknown as { headers: Headers }).headers.get('content-type') ?? ''
    const FormData = G['FormData'] as (new () => FormDataLike & { append(name: string, value: unknown, filename?: string): void }) | undefined
    if (!FormData) throw new TypeError('formData() needs FormData')
    const bytes = await this.#consume()
    const form = new FormData()
    if (/^application\/x-www-form-urlencoded\b/i.test(type)) {
      for (const [name, value] of new URLSearchParams(new TextDecoder().decode(bytes))) form.append(name, value)
      return form
    }
    const boundary = /^multipart\/form-data\b.*;\s*boundary=(?:"([^"]+)"|([^;\s]+))/i.exec(type)
    if (!boundary) throw new TypeError(`formData(): not a form (${type || 'no content type'})`)
    for (const part of multipartParts(bytes, boundary[1] ?? boundary[2]!)) {
      const disposition = /\bname="([^"]*)"(?:;\s*filename="([^"]*)")?/i.exec(part.headers['content-disposition'] ?? '')
      if (!disposition) continue
      const name = disposition[1]!
      if (disposition[2] === undefined) form.append(name, new TextDecoder().decode(part.body))
      else form.append(name, new Blob([part.body], { type: part.headers['content-type'] ?? 'application/octet-stream' }), disposition[2])
    }
    return form
  }
}

function multipartParts(bytes: Uint8Array, boundary: string): { headers: Record<string, string>; body: Uint8Array }[] {
  const find = (needle: Uint8Array, from: number): number => {
    outer: for (let i = from; i + needle.length <= bytes.length; i++) {
      for (let j = 0; j < needle.length; j++) if (bytes[i + j] !== needle[j]) continue outer
      return i
    }
    return -1
  }
  const delimiter = host.encodeUtf8(`--${boundary}`)
  const parts: { headers: Record<string, string>; body: Uint8Array }[] = []
  let at = find(delimiter, 0)
  while (at >= 0) {
    let start = at + delimiter.length
    if (bytes[start] === 0x2d && bytes[start + 1] === 0x2d) break
    if (bytes[start] === 0x0d) start += 2
    const headEnd = find(host.encodeUtf8('\r\n\r\n'), start)
    if (headEnd < 0) break
    const next = find(host.encodeUtf8(`\r\n--${boundary}`), headEnd + 4)
    if (next < 0) break
    const headers: Record<string, string> = {}
    for (const line of new TextDecoder().decode(bytes.subarray(start, headEnd)).split('\r\n')) {
      const colon = line.indexOf(':')
      if (colon > 0) headers[line.slice(0, colon).trim().toLowerCase()] = line.slice(colon + 1).trim()
    }
    parts.push({ headers, body: bytes.slice(headEnd + 4, next) })
    at = next + 2
  }
  return parts
}
