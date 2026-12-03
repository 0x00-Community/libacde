import type { Header } from './backend'
import { blobRead } from './blob'
import { concat } from './encoding'
import { host } from './host'
import { aliasedUrl, assetHead, exchange, headerOf, net, onDemandObject, route, typeOfName, unreachable } from './net'
import { observer, Tracked, type RequestKind } from './observe'
import { URL } from './url'

const KINDS: Readonly<Record<string, RequestKind>> = { image: 'image', style: 'stylesheet', font: 'font' }
const ACCEPT: Readonly<Record<string, string>> = {
  image: 'image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8',
  style: 'text/css,*/*;q=0.1',
}

function failed(url: string, message: string): void {
  const text = `Failed to load resource: ${url}: ${message}`
  if (net.log) host.print(2, text)
  observer?.console?.('error', text)
}

/** The types a stylesheet may come with, as Chromium checks them: text/css, or none said (an app's protocol handler answering
 * with a Blob of no type, as Zettlr's safe-file: does), or the type a server gives what it cannot tell. */
const STYLE_TYPES = new Set(['', 'text/css', 'application/x-unknown-content-type'])

function problem(destination: string, status: number, type: string): string | null {
  if (status < 200 || status > 299) return `the server responded with a status of ${status}`
  if (destination === 'style' && !STYLE_TYPES.has(type.split(';')[0]!.trim().toLowerCase())) return `its MIME type ('${type}') is not 'text/css'`
  return null
}

function served(kind: RequestKind, url: string, asset: { bytes: Uint8Array; type: string }): void {
  const tracked = Tracked.network(kind, 'GET', url)
  tracked?.response(200, 'OK', assetHead(asset))
  tracked?.received(asset.bytes.length, asset.bytes)
  tracked?.end(asset.bytes.length)
}

export function reportServed(url: string, destination: string, cached = false): void {
  if (!observer?.network?.recording()) return
  const kind = KINDS[destination] ?? 'fetch'
  if (cached) {
    const tracked = Tracked.network(kind, 'GET', url)
    const type = typeOfName(new URL(url).pathname)
    tracked?.response(200, 'OK', type ? [['content-type', type]] : [], true)
    tracked?.end(0)
    return
  }
  const routed = route(url, 'GET')
  if (routed && 'asset' in routed) return served(kind, url, routed.asset)
  const tracked = Tracked.network(kind, 'GET', url)
  tracked?.response(200, 'OK')
  tracked?.end(0)
}

const opaqueImages = new Set<string>()

function normal(url: string): string {
  try {
    return new URL(url).href
  } catch {
    return url
  }
}

export const imageOrigins = {
  opaque(url: string): boolean {
    return opaqueImages.has(normal(url))
  },
}

export function loadResource(given: string, destination: string, cors: string, done: (bytes: Uint8Array | null, opaque: boolean) => void): void {
  const url = aliasedUrl(given)
  const kind = KINDS[destination] ?? 'fetch'
  const onDemand = onDemandObject(url)
  if (onDemand) {
    blobRead(onDemand).then((bytes) => {
      served(kind, url, { bytes, type: onDemand.type })
      done(bytes, false)
    }, (error: unknown) => {
      Tracked.start(kind, 'GET', url)?.error(String((error as Error)?.message ?? error))
      failed(url, String((error as Error)?.message ?? error))
      done(null, false)
    })
    return
  }
  const routed = route(url, 'GET')
  if (!routed) {
    Tracked.start(kind, 'GET', url)?.error(unreachable(url))
    failed(url, unreachable(url))
    return done(null, false)
  }
  const font = destination === 'font'
  if ('asset' in routed) {
    if (routed.crossOrigin && (font || cors)) {
      Tracked.start(kind, 'GET', url)?.error('CORS: no Access-Control-Allow-Origin')
      failed(url, `CORS: No 'Access-Control-Allow-Origin' header is present on the requested resource.`)
      return done(null, false)
    }
    served(kind, url, routed.asset)
    if (routed.crossOrigin && destination === 'image') for (const at of [given, url]) opaqueImages.add(normal(at))
    return done(routed.asset.bytes, routed.crossOrigin === true)
  }
  const accept = ACCEPT[destination]
  const headers: Header[] = accept ? [['accept', accept]] : []
  const credentials = font || cors === 'anonymous' ? 'same-origin' : 'include'
  const request = { url, method: 'GET', headers, body: null, redirect: 'follow', credentials, mode: font || cors ? 'cors' : 'script' }
  const chunks: Uint8Array[] = []
  const own = new URL(net.base()).origin
  let wrong: string | null = null
  let opaque = false
  exchange(routed.target, request, {
    head(head) {
      wrong = problem(destination, head.status, headerOf(head.headers, 'content-type') ?? '')
      opaque = request.mode !== 'cors' && (new URL(url).origin !== own || new URL(head.url).origin !== own)
      if (opaque && destination === 'image') for (const at of [given, url]) opaqueImages.add(normal(at))
    },
    chunk(data) {
      chunks.push(data)
    },
    end() {
      if (wrong) failed(url, wrong)
      done(wrong && destination !== 'image' ? null : concat(chunks), opaque)
    },
    error(message) {
      failed(url, message)
      done(null, false)
    },
  }, kind)
}
