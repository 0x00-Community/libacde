import { File } from '../core/blob'
import { host } from '../core/host'
import { crlf, multipart } from '../core/net'
import { readAllBytes } from '../core/streams'
import { URLSearchParams } from '../core/url'

export type Entry = [string, string | File]

export type Enctype = 'application/x-www-form-urlencoded' | 'multipart/form-data' | 'text/plain'

export interface PostResource {
  readonly body: Uint8Array
  readonly type: string
}

export function scalar(text: string): string {
  return text.replace(/[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/g, '�')
}

export function enctypeOf(value: string | null): Enctype {
  const lower = value?.toLowerCase()
  return lower === 'multipart/form-data' || lower === 'text/plain' ? lower : 'application/x-www-form-urlencoded'
}

export function methodOf(value: string | null): 'get' | 'post' | 'dialog' {
  const lower = value?.toLowerCase()
  return lower === 'post' || lower === 'dialog' ? lower : 'get'
}

export function namePairs(entries: readonly Entry[]): [string, string][] {
  return entries.map(([name, value]) => [crlf(name), typeof value === 'string' ? crlf(value) : value.name])
}

export function urlencoded(pairs: readonly [string, string][]): string {
  return new URLSearchParams(pairs as [string, string][]).toString()
}

export function textPlain(pairs: readonly [string, string][]): string {
  return pairs.map(([name, value]) => `${name}=${value}\r\n`).join('')
}

export async function entityBody(entries: readonly Entry[], enctype: Enctype): Promise<PostResource> {
  if (enctype === 'application/x-www-form-urlencoded') return { body: host.encodeUtf8(urlencoded(namePairs(entries))), type: enctype }
  if (enctype === 'text/plain') return { body: host.encodeUtf8(textPlain(namePairs(entries))), type: enctype }
  const encoded = multipart(entries)
  return { body: encoded.bytes ?? (await readAllBytes(encoded.blob!.stream())), type: encoded.type }
}
