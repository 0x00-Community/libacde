import { DOMException } from '../../core/exception'
import { net } from '../../core/net'
import { imageOrigins } from '../../core/resources'
import { URL } from '../../core/url'

const tainted = new WeakSet<object>()

function own(): string {
  return new URL(net.base()).origin
}

function cleanUrl(url: string): boolean {
  if (!url) return true
  if (url.startsWith('data:')) return true
  let parsed: URL
  try {
    parsed = new URL(url)
  } catch {
    return false
  }
  if (parsed.protocol === 'blob:') return new URL(parsed.pathname).origin === own()
  return parsed.origin === own() && !imageOrigins.opaque(url)
}

export const origins = {
  taint(canvas: object): void {
    tainted.add(canvas)
  },
  canvasClean(canvas: object): boolean {
    return !tainted.has(canvas)
  },
  imageClean(urls: readonly string[]): boolean {
    return urls.every(cleanUrl)
  },
  check(canvas: object, what: string): void {
    if (tainted.has(canvas)) throw new DOMException(`Failed to execute '${what}': Tainted canvases may not be exported.`, 'SecurityError')
  },
}
