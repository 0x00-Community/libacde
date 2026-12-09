import { allows, install, SEVERED, type IframesNative, type WebInternals } from '@acde/dom'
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
  const send = (kind: string, url: string) => native.postParent(kind, page.window.location.origin, host.encodeUtf8(url))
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

async function documentOf(init: FrameInit, host: FrameNatives['host'], page: WebInternals): Promise<{ text: string; type?: string }> {
  if (init.srcdoc !== null) return { text: init.srcdoc }
  const asset = host.readAsset(init.url)
  if (asset) return { text: host.decode(asset, 'utf-8', false, false) }
  return PageSource.served(page.window as never, init.url)
}

export async function bootFrame(natives: FrameNatives): Promise<void> {
  bindNatives(natives)
  const { host, init, port } = natives
  Host.label = init.name
  const dom = natives.createDocument(init.width, init.height, init.scale, { resources: init.resources, dark: init.dark })
  const surface = claimSurface(natives.surface, '0', { frame: 0 }, host, natives.beforeWait)
  host.requestFrame = () => surface.requestFrame()
  const page = install(globalThis, dom, host, {
    url: init.url,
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
  if (natives.iframes) followInParent(page, natives.iframes, host)
  const rpc = new Rpc((message) => port.post(message))
  port.onMessage((message) => void rpc.receive(message))
  const web = new Host(page, dom, init.scale, new WindowList(rpc), FrameInput.of(page, natives.iframes))
  web.mac = Host.onMac()
  web.setActive(false)
  const source = await documentOf(init, host, page)
  await page.loadPage(source.text, source.type)
  await web.run(surface)
  web.close()
}
