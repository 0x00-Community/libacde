import type { Header } from './backend'
import { blobRead } from './blob'
import { concat } from './encoding'
import { host } from './host'
import { aliasedUrl, assetHead, exchange, headerOf, net, onDemandObject, ownOrigin, route, typeOfName, unreachable } from './net'
import { observer, Tracked, type RequestKind } from './observe'
import { URL } from './url'

const KINDS: Readonly<Record<string, RequestKind>> = { image: 'image', style: 'stylesheet', font: 'font', video: 'media', audio: 'media' }
const ACCEPT: Readonly<Record<string, string>> = {
  image: 'image/avif,image/webp,image/apng,image/svg+xml,image/*,*/*;q=0.8',
  style: 'text/css,*/*;q=0.1',
}

function failed(url: string, message: string): void {
  const text = `Failed to load resource: ${url}: ${message}`
  if (net.log) host.print(2, text)
  observer?.console?.('error', text)
}

function problem(destination: string, status: number, type: string, preload: boolean): string | null {
  if (status < 200 || status > 299) return `the server responded with a status of ${status}`
  if (!preload && destination === 'style' && type.split(';')[0]!.trim().toLowerCase() !== 'text/css') return `its MIME type ('${type}') is not 'text/css'`
  return null
}

function bodyDespite(destination: string, preload: boolean): boolean {
  return preload ? destination === '' : destination === 'image'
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

export function loadResource(
  given: string,
  destination: string,
  cors: string,
  done: (body: Uint8Array | number | null, opaque: boolean) => void,
  consumer?: number,
  preload = false,
): void {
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
    return done(routed.asset.bytes, routed.crossOrigin === true)
  }
  const accept = ACCEPT[destination]
  const headers: Header[] = accept ? [['accept', accept]] : []
  const credentials = font || cors === 'anonymous' ? 'same-origin' : 'include'
  const request = { url, method: 'GET', headers, body: null, redirect: 'follow', credentials, mode: font || cors ? 'cors' : 'script', destination, consumer }
  const chunks: Uint8Array[] = []
  const own = ownOrigin()
  let wrong: string | null = null
  let opaque = false
  let hidden = false
  let sealed: number | null = null
  exchange(routed.target, request, {
    head(head) {
      if (head.type === 'opaque') return void (hidden = true)
      wrong = problem(destination, head.status, headerOf(head.headers, 'content-type') ?? '', preload)
      opaque = request.mode !== 'cors' && (new URL(url).origin !== own || new URL(head.url).origin !== own)
    },
    chunk(data) {
      chunks.push(data)
    },
    sealed(handle) {
      sealed = handle
    },
    end() {
      if (hidden) return done(sealed, sealed !== null)
      if (wrong) failed(url, wrong)
      done(wrong && !bodyDespite(destination, preload) ? null : concat(chunks), opaque)
    },
    error(message) {
      failed(url, message)
      done(null, false)
    },
  }, kind)
}
