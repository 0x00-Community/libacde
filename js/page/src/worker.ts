import { Notices } from './notices'
import { appSchemes, install, installBackendTransport, linePort, observe } from '@acde/dom'
import type {
  AudioNative, BackendTransport, CaptureNative, CodecsNative, CookieNative, DeviceNative, DomNative, GpuNative, HostNative, IframesNative, Reporter, StorageNative, WebglNative,
  WorkersNative,
} from '@acde/dom'
import type { FrameInit, ServiceShape, WebInit } from './contract'
import { bootFrame, frameOpener } from './iframe/boot'
import { FrameInput } from './iframe/input'
import { Frame } from './frame'
import { WatchFeed } from './watched'
import { nativeModules, type ModuleNatives } from './modules/index'
import { FsModule } from './fsmodule'
import { Host } from './host'
import { claimSurface, type DialogNatives, type SurfaceNatives } from './native'
import { WindowFrames } from './windowframe'
import { DevHot } from './dev/hot'
import { DevToolsPage } from './devtools'
import { CssDomain } from './devtools/css'
import { DomDomain } from './devtools/dom'
import { PageDom } from './devtools/pagedom'
import { NetworkDomain } from './devtools/network'
import { PageDomain } from './devtools/page'
import { OverlayDomain } from './devtools/overlay'
import { DevRoutes, type DevRoute } from './dev/routes'
import { DevState, type DevSnapshot } from './dev/state'
import { Level, Log } from './log'
import { PageSource } from './page'
import { PageCalls, type FolderPicker } from './pagecalls'
import { PageInspect } from './dev/inspect'
import { PageRenderReport } from './dev/render'
import { Pinned } from './pinned'
import { RemoteBridge, WindowList, WindowSelf } from './remote'
import { Actions, type Operate } from './actions/index'
import { Permits } from './broker/access/approval/permits'
import type { Approval } from './broker/access/approval/permissions'
import type { CapabilityStatus } from '@acde/api/manifest'
import type { PinOptions } from '@acde/api'
import { Rpc } from './rpc'
import { readFileSync, readTextOr } from './sys/fs'
import { bindNatives, type Natives } from './sys/natives'
import { process } from './sys/process'
import { StartupTimeline } from './timeline'
import type { WorldControl, WorldOptions } from './world/index'
import { settle, worldFailure } from './world/settle'
import { WebAppPage, WindowTitle } from './webapp'
import { LaunchPort } from './launchport'
import { SourceMaps } from './dev/log'
import { PageZoom, zoomedSurface } from './zoom'

export interface WebNatives extends Natives, ModuleNatives {
  readonly host: HostNative & {
    onTaskEnd(fn: () => void): void
    setReporter(fn: Reporter): void
    requestFrame(): void
    readSourceMap?(url: string): Uint8Array | null
  }
  readonly port: { post(message: unknown): void; onMessage(fn: (message: unknown) => void): void }
  readonly init: WebInit
  readonly env: Record<string, string>
  createDocument(
    width: number,
    height: number,
    scale: number,
    options: { resources: { prefix: string; dirs: string[] }[]; dark: boolean },
  ): DomNative
  readonly surface: SurfaceNatives
  readonly dialog?: DialogNatives
  readonly gpu?: GpuNative
  readonly webgl?: WebglNative
  readonly audio?: AudioNative
  readonly codecs?: CodecsNative
  readonly workers?: WorkersNative
  readonly capture?: CaptureNative
  readonly device?: DeviceNative
  readonly storage?: StorageNative
  readonly cookies?: CookieNative
  readonly backend?: Omit<BackendTransport, 'port'>
  readonly picker?: FolderPicker
  readonly beforeWait?: () => void
  readonly iframes?: IframesNative
  readonly world?: { create(options: WorldOptions): Promise<WorldControl> }
}

export type PageNatives = Omit<WebNatives, 'init'> & { readonly init: WebInit | FrameInit }

export default function start(natives: PageNatives): Promise<void> {
  const { init } = natives
  return init.kind === 'frame' ? bootFrame({ ...natives, init }) : boot({ ...natives, init })
}

async function boot(natives: WebNatives): Promise<void> {
  bindNatives(natives)
  const { host, port, init } = natives
  Host.label = init.name

  let language = init.languages?.language
  const look = { resources: init.resources, dark: init.dark === true }
  const dom = natives.createDocument(init.width, init.height, init.scale, look)
  if (init.glass) dom.setGlass?.(init.glass.level, init.glass.reducedTransparency)
  if (init.accent) dom.setAccent?.(init.accent)
  if (init.reducedMotion) dom.setReducedMotion?.(true)
  const files = natives.sys !== undefined
  const framed = init.kind === 'window'
  const titlebar = init.titlebar ?? Frame.HEIGHT
  const choice = init.frame ?? WindowFrames.of(init.app ? init.app.frame : false)
  const claimed = WindowFrames.args(choice, titlebar)
  const frame = { frame: framed && claimed[0] !== 0 ? claimed[1] : 0, overlay: framed && claimed[0] === 2 }
  const zoom = new PageZoom()
  const surface = zoomedSurface(claimSurface(natives.surface, init.token, frame, host, natives.beforeWait), zoom)
  let contentOffset = surface.contentOffset
  if (framed && init.frame && surface.setFrame) contentOffset = surface.setFrame(...claimed)
  const windowTitle = new WindowTitle((text) => surface.setTitle(text), init.app?.label ?? init.name)
  const title = (text: string) => windowTitle.show(text)
  title('')
  host.requestFrame = () => surface.requestFrame()

  const htmlEntry = init.kind === 'window' && !!init.app && PageSource.isHtml(init.app.entry)
  // the page's own URL reads as the entry while the entry is its document (a single-page app's route); not when the backend gave it
  let ownIsEntry = true
  let own = (init.url ?? `${PageSource.ORIGIN}/`).split(/[?#]/)[0]
  let isAsset: (url: string) => boolean = () => false
  if (htmlEntry) {
    const read = host.readAsset.bind(host)
    const fallback = `${PageSource.ORIGIN}${PageSource.fallback(init.app!)}`
    isAsset = (url) => read(url) !== null
    host.readAsset = (url) => read(url) ?? (ownIsEntry && url.split(/[?#]/)[0] === own ? read(fallback) : null)
  }
  const maps = new SourceMaps(
    (url) => host.readAsset(url),
    (url) => host.readSourceMap?.(url) ?? null,
  )
  const report = host.reportError.bind(host)
  host.reportError = (error) => {
    const stack = (error as { stack?: unknown } | null)?.stack
    const mapped = typeof stack === 'string' ? maps.stack(stack) : null
    if (!mapped || mapped === stack) return report(error)
    const copy = new Error(String((error as { message?: unknown }).message ?? ''))
    Object.defineProperty(copy, 'stack', { value: mapped })
    report(copy, error)
  }
  const permits = new Permits(init.tier?.approvals, init.app?.label ?? init.kind)
  const rpc = new Rpc((message) => port.post(message))
  const launched = init.port ? new LaunchPort(init.port.data, linePort, (message) => port.post(message)) : null
  const access = {
    supported: (name: string) => init.tier?.capabilities?.statuses.find((s) => s.name === name)?.state !== 'unsupported',
    request: (name: string) => rpc.call('capabilities', 'request', [name]) as Promise<CapabilityStatus>,
  }
  const page = install(globalThis, dom, host, {
    url: (htmlEntry ? init.url : undefined) ?? `${PageSource.ORIGIN}/`,
    session: htmlEntry ? (init.history ?? null) : null,
    schemes: init.kind === 'window' ? (init.schemes ?? []) : [],
    ...init.languages,
    ...init.navigator,
    ...(natives.storage && { storage: natives.storage }),
    ...(natives.cookies && { cookies: natives.cookies }),
    gpu: natives.gpu,
    webgl: natives.webgl,
    audio: natives.audio,
    codecs: natives.codecs,
    workers: natives.workers,
    iframes: natives.iframes && frameOpener(natives.iframes, init),
    ...(natives.capture && { capture: permits.capture(natives.capture, access) }),
    ...(natives.device && { device: permits.device(natives.device, access) }),
    ...(init.screen && { screen: init.screen }),
  })
  const routes = natives.env['ACDE_DEV'] ? new DevRoutes(init.devRoutes ?? [], (id) => port.post({ devroute: id })) : null
  const dialogs: { accept: boolean; text?: string }[] = []
  let network: NetworkDomain | null = null
  if (routes) {
    observe({
      get network() {
        return network?.observer ?? null
      },
      dialog: (event) => {
        const answer = dialogs.shift() ?? null
        const accept = answer ? answer.accept : event.type === 'alert'
        const text = event.type === 'prompt' && accept ? (answer?.text ?? event.defaultValue) : null
        port.post({ devlog: 'dialog', time: Log.clock(), dialog: { type: event.type, message: event.message, defaultValue: event.defaultValue, answered: !!answer, accept, text } })
        return answer
      },
      console: (level, text) => port.post({ devlog: 'console', time: Log.clock(), level, text: maps.stack(text) }),
      error: (kind, text) => port.post({ devlog: 'error', time: Log.clock(), kind, text: maps.stack(text) }),
      request: (event) => port.post({ devlog: 'request', time: Log.clock(), event }),
      route: (_kind, method, url) => routes.match(method, url),
    })
  }
  Host.hook(host, page)

  const output = WindowSelf.output(init.screen?.width ?? 0, init.screen?.height ?? 0, init.scale, init.screen?.workArea)
  const alias = (from: string, path: string) => {
    if (!host.addUrlAlias) throw new TypeError('acde.window.alias: this runtime has no URL aliases')
    host.addUrlAlias(from, `${PageSource.ORIGIN}${path}`, PageSource.ORIGIN)
  }
  const frames = new WindowFrames(surface, titlebar, choice, (chosen, offset) => {
    contentOffset = offset
    void rpc.call('window', 'setFrame', [chosen]).catch(() => undefined)
  })
  const self = init.kind === 'window' && init.app ? new WindowSelf(rpc, surface, globalThis as never, init.request ?? null, output, alias, frames) : null
  self?.placed({ x: 0, y: 0, width: init.width, height: init.height }, init.hidden !== true)
  self?.tint(init.accent ?? null)
  self?.shade(init.wallTone ?? null)
  self?.useMaterial(init.app?.window?.material)
  if (self) page.onDragRegions((rects) => self.dragRegions(rects))
  const windows = new WindowList(rpc, init.windows)
  const bridge = new RemoteBridge(rpc, init, self, windows, permits)
  const actions = self && init.app ? new Actions(init.app.actions ?? [], (event) => void rpc.call('actions', 'event', [event]).catch(() => undefined)) : null
  if (actions) bridge.value['actions'] = actions.api
  if (natives.backend) installBackendTransport({ ...natives.backend, port: init.kind === 'window' && init.app?.backend ? init.app.backend.port : null })
  const web = new Host(page, dom, init.scale, windows, FrameInput.of(page, natives.iframes, zoom), zoom)
  web.mac = Host.onMac()
  const debug = !!natives.env['ACDE_DEBUG_DIR'] || !!natives.env['ACDE_DEV']
  const inspect = new PageInspect(page, dom, web, () => contentOffset)
  const rendering = new PageRenderReport(dom, () => contentOffset, surface.hosted === true)
  if (natives.env['ACDE_DEV']) {
    const href = () => String((page.window as { location?: { href?: unknown } }).location?.href ?? '')
    const source = PageDom.source(page, dom)
    DevToolsPage.install(host, (devtools) => {
      network = new NetworkDomain(devtools, href)
      return [
        PageDomain.create(devtools.frameId, href),
        DomDomain.create(source, (session, method, params) => devtools.emitTo(session, 'DOM', method, params)),
        CssDomain.create(source),
        OverlayDomain.create(PageDom.overlay(page, dom.highlight?.bind(dom))),
        network.domain(),
      ]
    })
  }
  rpc.serve(async (service, method, args) => {
    if (service === 'window' && self) return self.serve(method, args)
    if (service === 'inspect') return inspect.serve(method, args)
    if (service === 'dev' && method === 'state' && natives.env['ACDE_DEV']) return DevState.capture(page.window as never)
    if (service === 'dev' && method === 'clock' && natives.env['ACDE_DEV']) return await page.clock(args[0] as never)
    if (service === 'dev' && method === 'render' && natives.env['ACDE_DEV']) return rendering.report()
    if (service === 'debug' && method === 'eval' && debug) return await (0, eval)(String(args[0]))
    if (service === 'debug' && method === 'evalOn' && debug) {
      const element = page.nodeOf(Number(args[0]))
      if (!element) throw new Error(`no element ${String(args[0])} in this page (it is gone)`)
      const fn = (0, eval)(`(${String(args[1])})`) as (element: unknown, arg: unknown) => unknown
      if (typeof fn !== 'function') throw new Error('evalOn: code is a function of the element')
      return await fn(element, args[2])
    }
    if (service === 'debug' && method === 'stats' && debug) return dom.stats(Boolean(args[0]))
    throw new Error(`${init.name} serves no ${service}.${method}`)
  })
  let devhot = (): void => {}
  const managerPower = new WatchFeed()
  const fsRoots = new Notices()
  port.onMessage((message) => {
    if (rpc.receive(message)) return
    const m = message as {
      type?: string
      services?: Record<string, ServiceShape>
      dark?: boolean
      level?: number
      color?: string | null
      tone?: 'light' | 'dark' | null
      reducedTransparency?: boolean
      reduced?: boolean
      freeze?: boolean
      language?: string
      languages?: string[]
      width?: number
      height?: number
      scale?: number
      workArea?: { x: number; y: number; width: number; height: number }
      routes?: DevRoute[]
      capability?: string
      approval?: Approval
      status?: CapabilityStatus
    }
    if (launched?.take(m)) return
    switch (m.type) {
      case 'devroutes':
        return routes?.set(m.routes ?? [])
      case 'devdialog': {
        const d = m as { accept?: unknown; text?: unknown }
        if (routes) dialogs.push({ accept: d.accept !== false, ...(typeof d.text === 'string' && { text: d.text }) })
        return
      }
      case 'screen':
        if (m.width && m.height) page.setScreen({ width: m.width, height: m.height })
        if (m.width && m.height) self?.moved(WindowSelf.output(m.width, m.height, m.scale ?? self.output.scale, m.workArea))
        return
      case 'languages':
        language = m.language
        return page.setLanguages({ language: m.language, languages: m.languages })
      case 'colorscheme':
        dom.setDark?.(m.dark === true)
        return page.mediaChanged()
      case 'glass':
        return dom.setGlass?.(m.level ?? 0, m.reducedTransparency === true)
      case 'accent':
        dom.setAccent?.(m.color ?? '')
        return self?.tint(m.color ?? null)
      case 'walltone':
        return self?.shade(m.tone === 'light' || m.tone === 'dark' ? m.tone : null)
      case 'suspend':
        self?.emit('suspend')
        return page.setLifecycle(m.freeze === true ? 'frozen' : 'throttled')
      case 'operate':
        return void actions?.operate(m as unknown as Operate)
      case 'cancel':
        return void actions?.cancel(String((m as { id?: unknown }).id ?? ''))
      case 'resume':
        page.setLifecycle('running')
        return self?.emit('resume')
      case 'motion':
        return dom.setReducedMotion?.(m.reduced === true)
      case 'devhot':
        return devhot()
      case 'services':
        return bridge.replaceServices(m.services ?? {})
      case 'fsroots':
        return fsRoots.emit('roots', FsModule.rootsEvent(m as { added?: unknown; removed?: unknown }))
      case 'power':
        return managerPower.push((m as { event?: unknown }).event)
      case 'permit':
        return m.capability && m.approval ? bridge.permit(m.capability, m.approval, m.status ?? null) : undefined
      case 'openedclosed':
        return app?.openedClosed(Number((m as { window?: unknown }).window))
      case 'navigate': {
        const { url, replace } = m as { url?: unknown; replace?: unknown }
        if (app && typeof url === 'string') page.navigateFromOpener(url, replace === true ? 'replace' : 'auto')
        return
      }
      default:
        web.deliver([m] as never)
    }
  })
  if (self) {
    self.emit('activate')
    self.onVisible = (visible) => page.setVisible(visible)
  }
  const privateDirectory = natives.storage?.privateDirectory ? () => natives.storage!.privateDirectory!() : null
  const notify = access.supported('notifications')
  const setup = { picker: natives.picker ?? null, label: init.app?.label ?? null, language: () => language, privateDirectory, notify }
  const calls = new PageCalls(page, rpc, init.name, setup)
  web.handOver = calls
  bridge.handOver = calls
  if (self) self.handOver = calls
  web.onActivation = (active) => self?.emit(active ? 'activate' : 'deactivate')
  web.onGrab = (event) => self?.emit(event.kind === 'lost' ? 'grablost' : 'grab', event)
  web.onMenuKey = (keycode, modifiers) => self?.menuKey(keycode, modifiers, web.mac) ?? false
  web.onState = (state, previous) => self?.changed(state, previous)
  web.onBounds = (bounds) => self?.placed(bounds)
  web.onHostControls = (on) => self?.hostControlsChanged(on)
  if (self) {
    self.onServeScheme = (name, standard) => {
      appSchemes.add(name, standard)
      void rpc.call('window', 'serveScheme', [name.toLowerCase(), standard]).catch(() => undefined)
    }
    self.onLoad = (url, history) => page.userAgentNavigate(url === null ? null : new globalThis.URL(url, page.env.url).href, history)
    self.onZoom = (factor) => web.setZoom(factor)
    self.zoomOf = () => web.zoom
  }
  web.onFrameButton = (key) => {
    if (!self) return
    if (key === 'close') void rpc.call('window', 'requestClose').catch(() => undefined)
    else if (key === 'minimize') void self.api.minimize()
    else if (key === 'fullscreen' || key === 'restore') self.api.requestState(key === 'fullscreen' ? 'fullscreen' : 'normal')
  }
  if (init.kind === 'desktop') {
    web.onFirstFrame = () => void rpc.call('page', 'shown').catch(() => undefined)
    const pinned = new Pinned(rpc, surface, dom, page as never, init.anchors === true, zoom)
    web.onPanelMove = (id, extent) => pinned.extend(id, extent)
    web.onPanelEnded = (id, why) => pinned.ended(id, why)
    bridge.value['desktop'] = {
      ...(bridge.value['desktop'] as object),
      pin: (element: Element, options?: PinOptions) => pinned.pin(element, options),
      ...Frame.grabs(surface),
    }
  }
  if (bridge.value['desktop']) bridge.value['desktop'] = { ...(bridge.value['desktop'] as object), ...Frame.desktop(surface) }
  const modules = nativeModules(natives, {
    language: () => language,
    power: managerPower,
    roots: fsRoots,
    unlend: async (root) => void (await rpc.call('page', 'unlend', [root])),
    choose: (options) => rpc.call('page', 'choose', [options]),
    lentFile: (handle) => calls.lentFile(handle),
  })
  Object.assign(bridge.value, modules)
  bridge.define(host)
  const app = self ? new WebAppPage(page, rpc, init.name, natives.dialog ?? null, init.opens ?? 'not-here') : null
  if (init.kind === 'desktop') WebAppPage.reloadable(page, rpc, init.name)
  StartupTimeline.mark('page load started')
  const located = htmlEntry && files && !PageSource.isServer(init.app!.entry) ? PageSource.located(init.url, init.resources ?? []) : null
  const htmlPage = htmlEntry && files ? PageSource.htmlFor(init.app!, init.url, init.resources ?? []) : null
  const asset = htmlEntry && !files ? host.readAsset(`${PageSource.ORIGIN}${init.app!.entry}`) : null
  const schemeDocument = htmlEntry && !!init.app?.backend && !!init.url && appSchemes.documentUrl(init.url)
  // a form's POST: the document is the answer to it, whatever the path, and never the entry file
  const post = htmlEntry ? page.documentResource() : null
  const served = htmlEntry && (PageSource.isServer(init.app!.entry) || schemeDocument || !!post)
  const fromBackend = !served && !located && htmlEntry && !!init.app?.backend && PageSource.fromBackend(init.url, isAsset)
  // asking the backend must not read the page's own URL as the entry; it does again if the backend gives no page
  if (fromBackend || schemeDocument || post) ownIsEntry = false
  const asked = init.url ?? `${PageSource.ORIGIN}/`
  const answered = served ? await PageSource.served(page.window as never, asked, post) : null
  const fetched = answered ?? (fromBackend ? await PageSource.backendPage(page.window as never, asked) : null)
  if (fromBackend && !fetched) ownIsEntry = true
  // redirected to a GET (303, or 301 / 302 after a POST): reloading this document asks with a GET again
  if (post && !answered?.posted) page.dropDocumentResource()
  // the backend redirected the window's first request: the document is at the address it landed on, before any script
  // runs (the preload's location.href and the page's base URL both name it), as a browser's document has its response's URL
  if (fetched && fetched.url !== asked) page.window.history.replaceState(null, '', fetched.url)
  if (located && !fetched && located.url !== asked) {
    page.window.history.replaceState(null, '', located.url)
    own = located.url.split(/[?#]/)[0]
  }
  // a redirect that landed on one of the app's HTML files: the document is that file (acdev dev rereads it to swap in place)
  const landedPage = fetched && fetched.url !== asked ? PageSource.htmlFile(fetched.url, init.resources ?? []) : null
  const html =
    init.kind === 'desktop'
      ? init.standalone
        ? standalone(init.standalone)
        : readFileSync(init.page!, 'utf8')
      : fetched
        ? fetched.text
        : htmlPage
          ? PageSource.html(htmlPage, init.resources)
          : asset
            ? host.decode(asset, 'utf-8', false, false)
            : PageSource.window(init.app!, init.theme ?? '')
  if (natives.env['ACDE_DEV']) {
    for (const code of init.devInit ?? []) {
      try {
        ;(0, eval)(code)
      } catch (error) {
        page.reportError(error)
      }
    }
  }
  const preload = init.kind === 'window' ? init.app?.window?.preload : undefined
  if (preload) {
    const url = PageSource.assetUrl(preload, init.resources ?? [])
    try {
      if (init.app?.window?.world === 'isolated') {
        if (!natives.world) throw new Error('Isolated preloads require native world support')
        const create = natives.world.create
        const options: WorldOptions = {
          origin: String(page.window.location.origin),
          backendPort: init.app.backend ? init.app.backend.port : null,
          mode: 'isolated',
          importInMain: (inMain) => host.importModule(inMain),
        }
        try {
          const world = await settle(create(options), (control) => control)
          world.defineModules(Object.entries(bridge.value))
          await settle(world.importModule(url), () => undefined)
        } catch (error) {
          throw worldFailure(error)
        }
      } else {
        await host.importModule(url)
      }
    } catch (error) {
      page.reportError(error)
    }
  }
  await page.loadPage(html, fetched?.type)
  launched?.hand(page.window as never)
  if (init.kind === 'window' && Frame.height(init.app, init.titlebar) > 0) Frame.followScheme(page.window as never, surface, (run) => void setTimeout(run, 50))
  if (init.devState) {
    DevState.restore(page.window as never, init.devState as DevSnapshot, (restored, missed) =>
      Log.write(Level.Info, 'acde_host', `[${init.name}] acde dev: state restored (${restored} kept${missed ? `, ${missed} not found` : ''})`),
    )
  }
  const reread = !natives.env['ACDE_DEV'] || !files
    ? null
    : init.kind === 'desktop'
      ? init.standalone
        ? null
        : () => readFileSync(init.page!, 'utf8')
      : landedPage
        ? () => PageSource.html(landedPage, init.resources)
        : !served && htmlPage
          ? () => PageSource.html(htmlPage, init.resources)
          : null
  const parser = (page.window as never as { DOMParser: ConstructorParameters<typeof DevHot>[1] }).DOMParser
  const hot = reread
    ? new DevHot(page.window.document as never, parser, page.window.location.href, {
        read: (src) => {
          const path = new globalThis.URL(src, page.window.location.href).pathname
          const file = PageSource.file(path, init.resources ?? [])
          return file ? readTextOr(file, null) : null
        },
        liveEdit: (url, source) => (host.liveEdit ? host.liveEdit(url, source) : 'no live edit here'),
      }, html)
    : null
  devhot = () => {
    let why: string | null = 'no page source to reread'
    try {
      if (hot && reread) why = hot.apply(reread())
    } catch (error) {
      why = (error as Error).message
    }
    Log.write(Level.Info, 'acde_host', `[${init.name}] acde dev: ${why === null ? 'hot swapped in place' : `reloading (${why})`}`)
    if (why !== null) void rpc.call('page', 'devreload').catch(() => undefined)
  }
  title(page.window.document.title ?? '')
  if (self) self.onTitle = title
  if (app) app.onTitle = title
  app?.loaded(htmlEntry)
  StartupTimeline.mark(init.kind === 'desktop' ? 'desktop loaded' : 'loaded')
  await web.run(surface)
  web.close()
  if (files) process.exit(0)
}

function standalone(app: string): string {
  return `<!doctype html><html lang="zh-Hans"><head><meta charset="utf-8"><title>${PageSource.escape(app)}</title><style>
html, body { margin: 0; width: 100%; height: 100%; overflow: hidden; background: #2b2733; }
</style></head><body></body></html>`
}
