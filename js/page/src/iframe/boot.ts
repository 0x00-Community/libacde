import { allows, install, installBackendTransport, SEVERED, type FrameDocument, type IframesNative, type WebInternals } from '@acde/dom'
import type { FrameInit } from '../contract'
import { Host } from '../host'
import { FrameInput } from './input'
import { claimSurface } from '../native'
import { PageSource } from '../page'
import { WindowList } from '../remote'
import { Rpc } from '../rpc'
import { bindNatives } from '../sys/natives'
import type { WebNatives } from '../worker'

export type FrameNatives = Omit<WebNatives, 'init'> & { readonly init: FrameInit }

type Inherited = Pick<FrameInit, 'dark' | 'languages' | 'navigator'>

export function frameOpener(native: IframesNative, from: Inherited): IframesNative {
  const { dark, languages, navigator } = from
  return {
    ...native,
    open: (element, source) => {
      const given = { ...source, dark, languages, navigator }
      return native.open(element, given)
    },
  }
}

function followInParent(page: WebInternals, native: IframesNative, host: FrameNatives['host']): void {
  const send = (kind: string, url: string) => native.postParent(kind, '*', host.encodeUtf8(url))
  page.env.navigate = (url, target, session) => {
    if (session?.entries[session.index]?.resource) return host.print(1, `acde-dom: a form POST to ${url.slice(0, 120)} is not sent: a frame loads its documents with GET only`)
    send(target === '_self' ? 'navigate' : target === '_parent' ? 'parent' : target === '_top' ? 'top' : 'open', url)
  }
  page.env.open = (url) => {
    if (url) send('open', url)
    return SEVERED
  }
  page.env.reload = () => send('navigate', page.env.url)
}

function failed(url: string, reason: string): string {
  const esc = PageSource.escape
  const body = `<body style="font: 14px/1.5 system-ui, sans-serif; padding: 24px"><p>${esc(url)}: ${esc(reason)}</p></body>`
  return `<!doctype html><html><head><meta charset="utf-8"><title>${esc(url)}</title></head>${body}</html>`
}

async function documentOf(loaded: FrameDocument, host: FrameNatives['host'], page: WebInternals): Promise<{ text: string; type?: string }> {
  if (loaded.text !== undefined) return { text: loaded.text }
  if (loaded.error !== undefined) return { text: failed(loaded.url, loaded.error) }
  if (loaded.bytes) return { text: host.decode(loaded.bytes, 'utf-8', false, false), ...(loaded.type && { type: loaded.type }) }
  const asset = host.readAsset(loaded.url)
  if (asset) return { text: host.decode(asset, 'utf-8', false, false) }
  return PageSource.served(page.window as never, loaded.url)
}

function loadOf(init: FrameInit, native: IframesNative | undefined): Promise<FrameDocument> {
  if (native) return native.document()
  return Promise.resolve({ url: init.url, ...(init.srcdoc === null ? { error: 'the frame has no way to load its document' } : { text: init.srcdoc }) })
}

export async function bootFrame(natives: FrameNatives): Promise<void> {
  bindNatives(natives)
  const { host, init, port } = natives
  Host.label = init.name
  const loaded = await loadOf(init, natives.iframes)
  const dom = natives.createDocument(init.width, init.height, init.scale, { dark: init.dark })
  const surface = claimSurface(natives.surface, '0', { frame: 0 }, host, natives.beforeWait)
  host.requestFrame = () => surface.requestFrame()
  const page = install(globalThis, dom, host, {
    url: loaded.url,
    ...init.languages,
    ...init.navigator,
    ...(natives.cookies && { cookies: natives.cookies }),
    gpu: natives.gpu,
    webgl: natives.webgl,
    audio: natives.audio,
    workers: natives.workers,
    iframes: natives.iframes && frameOpener(natives.iframes, init),
    parentOrigin: init.parentOrigin,
    scripting: allows(init.sandbox, 'allow-scripts'),
    opaqueOrigin: !allows(init.sandbox, 'allow-same-origin'),
    sandbox: init.sandbox,
    parentIsFrame: init.inFrame ?? false,
  })
  Host.hook(host, page)
  if (natives.backend) installBackendTransport({ ...natives.backend, port: null })
  if (natives.iframes) followInParent(page, natives.iframes, host)
  const rpc = new Rpc((message) => port.post(message))
  port.onMessage((message) => void rpc.receive(message))
  const web = new Host(page, dom, init.scale, new WindowList(rpc), FrameInput.of(page, natives.iframes))
  web.mac = Host.onMac()
  web.setActive(false)
  const source = await documentOf(loaded, host, page)
  await page.loadPage(source.text, source.type)
  await web.run(surface)
  web.close()
}
