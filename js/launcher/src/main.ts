import { installCore } from '@acde/dom/core'
import type { FrameChoice, WebInit, WebTier } from '../../page/src/contract'
import type { FileFilter, Lent, WebGrants, WebThreadHandle } from '../../page/src/sys/natives'
import { bindNatives, type Natives } from '../../page/src/sys/natives'
import { sys } from './sys/natives'
import { Manifest } from '@acde/api/manifest'
import { Log } from '../../page/src/log'
import { screenshotFile } from './sys/os'
import { onceSignal, process } from './sys/process'
import { Rpc } from '../../page/src/rpc'
import { SessionLanguage } from '../../page/src/language'
import { PageSource } from '../../page/src/page'
import { SessionHistory } from '../../page/src/history'
import { ServedSchemes } from './app/schemes'
import { appIconFile, desktopInit, hostNavigator, webInit, type Place } from './app/app'
import { FakeLock } from './app/lock'
import { BeforeClose } from './app/close'
import { PageCalls } from './app/page'
import { Lending } from './app/lending'
import type { WireMenu } from '../../page/src/contract'
import { LaunchArgs } from './args'
import { pastesFromMenu } from './app/paste'
import { askDialog, asked, refused, route, shotData, unsupported, wallpaperOf, wantsData, wrapped, type ShotSize } from './app/calls'
import {
  APP_PAGE_EVENTS, rejectingCalls, sessionOf, windowGrant, type ManagerEvent, type ManagerLink, type ServiceShape, type Session,
} from './manager/manager'
import { WindowSnapshots, type ShellEvent } from './app/events'
import { holdTheLoop, ServiceHost } from './manager/service'
import { DevChannel, type DevOpen, type DevOpened, type DevShell, type DevTarget } from './dev/dev'
import { DevTrace } from './devtrace'
import { DevToolsEndpoint, type NativeDevTools } from './dev/devtools'
import { managerRelay, type DevRelay } from './dev/relay'
import { Inspect, type InspectHost, type InspectShell, type PlaceChange, type PlayEvent } from './dev/inspect'
import { GuestWindows } from './dev/guest'
import { standalone } from './standalone'
import { DesktopPanels, rect } from './panels'
import type { Fresh, Seat } from './local/session'
import { localDesktop, type LocalDesktopParts } from './local/desktop'
import { singleApp, type SingleAppParts } from './single/session'
import { Frame } from '../../page/src/frame'
import { WindowFrames } from '../../page/src/windowframe'
import { AppBackend, BackendReload, SharedBackend, type BackendHandle, type ReloadCause } from './backend/backend'
import { BackendCallsHost, hostMessageBox, mayChoose } from './backend/calls'
import { fixedScheme, followAppearance, type AppearanceChange, type AppearancePortal, type Glass, WallToneOf } from './app/appearance'
import { PagePort } from './manager/pageport'
import { LentCallbacks } from './manager/lent'
import { StorageHold } from './app/storage'
import type { Grant, GrantOptions, LauncherShell } from './shell'

interface LauncherNatives extends Natives {
  readonly native: {
    readonly Windows?: { connect(): LauncherShell }
    readonly Shell?: { broker(options?: { title?: string; icon?: string }): LauncherShell }
    readonly Manager?: { connect(): ManagerLink }
    readonly DevTools?: NativeDevTools
    readonly Appearance?: AppearancePortal
  }
}

const HEAP_MB = 256
const STOP = new Set(['close', 'exit', 'quit'])
const CLOSE_WAIT_MS = 3000
type WindowState = 'normal' | 'minimized' | 'filled' | 'fullscreen'
const STATES: readonly string[] = ['normal', 'minimized', 'filled', 'fullscreen'] satisfies WindowState[]

class Launcher {
  static readonly SIGNALS = ['SIGTERM', 'SIGINT', 'SIGHUP'] as const
  static readonly DEV_SETTLE_MS = 1000
  readonly #shell: LauncherShell
  readonly #snapshots = new WindowSnapshots()
  readonly #held: ShellEvent[] = []
  readonly #replays: boolean
  #wake: (() => void) | null = null
  #ended: number | null = null
  readonly #trace = DevTrace.of(process.env, (line) => process.stderr.write(line))
  #rpc: Rpc | null = null
  #thread: WebThreadHandle | null = null
  #menus: readonly WireMenu[] = []
  #init: WebInit | null = null
  #window = 0
  #closing = false
  readonly #beforeClose = new BeforeClose()
  #reloading = false
  #frame: FrameChoice | null = null
  #keptHidden: boolean | null = null
  readonly #shortcuts = new Map<string, [string, string]>()
  readonly #panels: DesktopPanels
  #services: Readonly<Record<string, ServiceShape>> = {}
  readonly #dev: DevChannel
  readonly #lock = new FakeLock()
  #title: string
  readonly #pages: PageCalls
  readonly #lending: Lending
  readonly #lent: LentCallbacks
  readonly #devtools: DevToolsEndpoint
  #inspect: Inspect | null = null
  readonly #guest: GuestWindows | null
  readonly #relay: DevRelay | null
  #devState: unknown = null
  readonly #backend: BackendHandle | null
  readonly #port: PagePort | null
  #glass: Glass = { level: 0, reducedTransparency: false }
  #reducedMotion = false
  #accent: string | null = null
  readonly #walls = new WallToneOf(() => this.#shell.windows().find((r) => (r.window ?? r.id) === this.#window)?.output ?? null,
    (tone) => this.#thread?.post({ type: 'walltone', tone }))

  readonly #seat: Seat | null
  #grants: WebGrants | null = null
  #tier: WebTier | null = null
  readonly #storage = new StorageHold(() => sys())

  constructor(natives: LauncherNatives, readonly session: Session, readonly manager: ManagerLink | null, readonly args: LaunchArgs, seat: Seat | null = null) {
    this.#seat = seat
    this.#shell = seat?.shell ?? Launcher.shell(natives, session.label, session.kind === 'app' && session.found ? appIconFile(session.found) : null)
    this.#replays = !natives.native.Windows
    this.#shell.onEvents(() => this.#notified())
    this.#panels = new DesktopPanels(this.#shell)
    manager?.onEvents(() => this.#notified())
    this.#services = session.services
    this.#title = session.label
    const report = process.env['ACDE_DEV'] ? (code: string, text: string) => this.#thread?.post({ rpc: 'violation', code, text }) : null
    this.#lent = new LentCallbacks({ send: (frame) => manager?.send?.(frame), report })
    this.#lending = new Lending({
      manager, local: seat !== null, app: () => this.session.found?.app.id, post: (message) => this.#thread?.post(message),
      drop: () => this.#thread?.dropped() ?? null,
    })
    this.#pages = new PageCalls({
      label: session.label,
      title: () => this.#title,
      language: () => SessionLanguage.of(process.env, sys().languages()).language,
      openFiles: (title: string, multiple: boolean, filters: readonly FileFilter[]) => this.#lending.openFiles(title, multiple, filters),
      saveFile: (title: string, name: string, filters: readonly FileFilter[]) => this.#lending.saveFile(title, name, filters),
      choose: (kind: 'open' | 'save' | 'folder', title: string, multiple: boolean, filters: readonly FileFilter[], name: string) => {
        try {
          mayChoose(this.session.found?.app)
        } catch (error) {
          return Promise.reject(error as Error)
        }
        return this.#lending.choose(kind, title, multiple, filters, name)
      },
      folder: (title: string, writable: boolean) => this.#lending.folder(title, writable),
      unlend: (name: string) => this.#lending.revoke(name),
      dropped: () => this.#lending.dropped(),
      ...(this.#shell.notify && { notify: (title: string, body: string, subtitle: string) => this.#shell.notify!(title, body, subtitle) }),
    })
    const relay = seat ? null : managerRelay(manager)
    this.#relay = relay
    this.#guest = manager && !seat ? new GuestWindows(GuestWindows.roleOf(session)) : null
    const page = () => {
      const target = this.#target()
      return target && { ...target, url: this.#init?.url ?? null }
    }
    const fixed = fixedScheme(process.env)
    this.#devtools = new DevToolsEndpoint(seat ? seat.devtools : natives.native.DevTools, relay ?? this.#shell, page, relay?.announce)
    this.#dev = new DevChannel({
      shell: this.#shell,
      devtools: this.#devtools,
      page: () => this.#target(),
      inspect: () => this.#inspector(),
      reload: () => this.#devReload(false),
      open: (given) => this.#devOpen(given),
      origin: () => Date.now() - Log.clock(),
      appearance: (change) => {
        this.#appearance(change)
        return this.#glass
      },
      ...(relay && { respond: relay.respond, managed: true }),
      ...(this.#guest && { place: (windows: unknown) => this.#guest!.place(windows) }),
      production: !process.env['ACDE_DEV'],
      trace: this.#trace,
    }, fixed === true)
    void followAppearance(seat?.appearance ?? natives.native.Appearance, fixed !== null, (change) => this.#appearance(change))
    this.#backend = session.kind === 'app' && session.found?.app.backend ? AppBackend.of(session.found, seat?.backend ?? this.#ownBackendHost()) : null
    const port = manager?.welcome.port
    this.#port = port ? new PagePort(port.data ?? null, manager.connectBackend?.bind(manager), (line) => process.stderr.write(`acdev: ${line}\n`)) : null
  }

  #ownBackendHost(): BackendCallsHost {
    return new BackendCallsHost({
      app: () => this.session.found?.app,
      choose: (choice) => this.#lending.choose(choice.kind, choice.title, choice.multiple, choice.filters, choice.name),
      messageBox: hostMessageBox,
      ended: () => this.#end(0, "the app's backend ended"),
    })
  }

  static localParts(natives: LauncherNatives, args: LaunchArgs): LocalDesktopParts {
    return {
      shell: (title, icon) => Launcher.shell(natives, title, icon),
      ...(natives.native.DevTools && { devtools: natives.native.DevTools }),
      ...(natives.native.Appearance && { nativeAppearance: natives.native.Appearance }),
      launcher: (given, link, seat) => new Launcher(natives, given, link, args, seat),
      service: (link, welcome, generation) => new ServiceHost(link, welcome, natives.native as unknown as Record<string, unknown>, holdTheLoop, generation),
      signals: Launcher.SIGNALS,
    }
  }

  static singleParts(natives: LauncherNatives, args: LaunchArgs): SingleAppParts {
    return {
      shell: (title, icon) => Launcher.shell(natives, title, icon),
      ...(natives.native.DevTools && { devtools: natives.native.DevTools }),
      ...(natives.native.Appearance && { nativeAppearance: natives.native.Appearance }),
      launcher: (session, seat) => new Launcher(natives, session, null, args, seat),
      signals: Launcher.SIGNALS,
    }
  }

  static shell(natives: LauncherNatives, title: string, icon: string | null = null): LauncherShell {
    const { Windows, Shell } = natives.native
    if (Windows) return Windows.connect()
    if (Shell) return Shell.broker({ title, ...(icon !== null && { icon }) })
    throw new Error('the runtime offers no windows: neither native.Windows (acdes) nor native.Shell (acdev)')
  }

  static place(shell: LauncherShell, window: number, change: PlaceChange): readonly [number, number, number, number] {
    const row = shell.windows().find((r) => (r.window ?? r.id) === window)
    const width = change.width ?? row?.width ?? 0
    const height = change.height ?? row?.height ?? 0
    shell.place(window, change.x, change.y, width, height)
    const now = shell.windows().find((r) => (r.window ?? r.id) === window)
    return now ? [now.x, now.y, now.width, now.height] : [change.x, change.y, width, height]
  }

  #inspectShell(): InspectShell {
    const shell = this.#shell
    return {
      focus: (window) => shell.focus(window),
      ...(shell.setState && { setState: (window, state) => shell.setState!(window, state) }),
      ...(shell.setTopmost && { setTopmost: (window, on) => shell.setTopmost!(window, on) }),
      place: (window, change) => Promise.resolve(Launcher.place(shell, window, change)),
      windows: () => this.#panels.over(shell.windows()),
      ...(shell.menus && { menus: (window) => shell.menus!(window) }),
      inject: (event) => {
        if (!shell.inject) throw new Error('input: this runtime injects no input here (in a guest it goes through the manager)')
        shell.inject(event)
      },
      play: (events) => {
        if (!shell.injectSequence) return Promise.reject(new Error('input: this runtime plays no input here (in a guest it goes through the manager)'))
        return shell.injectSequence(events)
      },
      commit: (text) => {
        if (!shell.commitText) return false
        shell.commitText(text)
        return true
      },
    }
  }

  #inspector(): Inspect {
    if (this.#inspect) return this.#inspect
    const others = this.#seat?.windows
    const host: InspectHost = {
      shell: this.#inspectShell(),
      web: (window) => (window === this.#window ? this.#rpc : (others?.web(window) ?? null)),
      record: (window) => (window === this.#window ? this.page().record : (others?.record(window) ?? null)),
      panel: (window) => this.#panels.has(window),
      close: (window) => (window === this.#window ? this.close(true) : others ? others.close(window) : Promise.resolve(this.#shell.close(window))),
      hide: (window, hidden) => this.#shell.hide(window, hidden),
      open: () => Promise.reject(new Error(`open: ${DevChannel.SINGLE}`)),
      accessibility: () => Promise.resolve(null),
      records: () => others?.records() ?? [this.#window],
      ...(others && { ref: (window: number) => others.ref(window) }),
    }
    const relay = this.#relay
    const manager = this.manager
    const play = manager && ((events: readonly PlayEvent[]) => manager.call('dev', 'input', [events]))
    const extras = { ...(relay && { inject: relay.inject, window: relay.window }), ...(play && { play }), panels: () => this.#panels.rows() }
    this.#inspect = new Inspect(this.#guest ? this.#guest.host(host, () => this.#window, extras) : host)
    return this.#inspect
  }

  #target(): DevTarget | null {
    const init = this.#init
    const rpc = this.#rpc
    if (!init || !rpc || this.#closing) return null
    const desktop = this.#desktop
    const kind = desktop ? 'desktop' as const : 'app' as const
    const app = desktop ? null : (this.session.found?.app.id ?? null)
    const call = (service: string, method: string, args: readonly unknown[]) => rpc.call(service, method, args)
    const post = (message: Record<string, unknown>) => this.#thread?.post(message)
    const frame = desktop ? 0 : WindowFrames.offset(this.#frame ?? WindowFrames.of(this.session.found?.app.frame), this.#titlebar)
    const lock = this.session.lock ? { lock: true } : {}
    const window = this.#guest?.global(this.#window) ?? this.#window
    return { name: init.name, app, kind, window, title: this.#title, frame, ...lock, call, post }
  }

  get #desktop(): boolean {
    return this.session.kind === 'desktop'
  }

  #place(): Place {
    return {
      width: this.args.width,
      height: this.args.height,
      scale: this.args.scale,
      languages: SessionLanguage.of(process.env, sys().languages()),
      navigator: hostNavigator(process.platform),
      host: { platform: process.platform, mode: this.#seat ? (this.#seat.mode ?? 'desktop') : this.manager ? 'session' : 'standalone' },
      ...this.#look,
    }
  }

  get #look(): Pick<Place, 'dark' | 'accent' | 'wallTone' | 'glass' | 'reducedMotion' | 'titlebar'> {
    const titlebar = this.#titlebar
    return { dark: this.#dev.dark, accent: this.#accent, wallTone: this.#walls.tone, glass: this.#glass, reducedMotion: this.#reducedMotion, titlebar }
  }

  get #titlebar(): number {
    return this.#shell.titlebarHeight?.() ?? Frame.HEIGHT
  }

  #appearance({ dark, accent, glass, reducedTransparency, reducedMotion, wallTones, primaryOutput }: AppearanceChange): void {
    if (dark !== undefined) this.#dev.follow(dark)
    this.#walls.take({ wallTones, primaryOutput })
    if (accent !== undefined && accent !== this.#accent) {
      this.#accent = accent
      this.#thread?.post({ type: 'accent', color: accent })
    }
    if (reducedMotion !== undefined && reducedMotion !== this.#reducedMotion) {
      this.#reducedMotion = reducedMotion
      this.#thread?.post({ type: 'motion', reduced: reducedMotion })
    }
    const next: Glass = { level: glass ?? this.#glass.level, reducedTransparency: reducedTransparency ?? this.#glass.reducedTransparency }
    if (next.level === this.#glass.level && next.reducedTransparency === this.#glass.reducedTransparency) return
    this.#glass = next
    this.#thread?.post({ type: 'glass', ...next })
  }

  #grant(): Grant {
    if (this.#desktop) return this.#shell.grant({ desktop: true })
    if (this.#seat?.grant) {
      const kept = this.#keptHidden === null ? {} : { hidden: this.#keptHidden }
      return this.#shell.grant({ ...this.#seat.grant(), ...(this.#window !== 0 && { window: this.#window }), ...kept })
    }
    return this.#shell.grant({ window: 1, mode: 'fullscreen', host: true, ...windowGrant(this.manager?.welcome, this.session.found!.app.size) })
  }

  lifecycle(signal: 'suspend' | 'resume'): void {
    const freeze = this.session.found?.app.lifecycle.suspendable === true
    this.#thread?.post(signal === 'suspend' ? { type: 'suspend', freeze } : { type: 'resume' })
  }

  start(): void {
    const grant = this.#grant()
    this.#window = grant.window
    const { session } = this
    const welcome = this.manager?.welcome
    const adopted = this.#lending.adopt(welcome?.lent, welcome?.fds)
    const request = this.#seat ? session.request : Lending.entered(session.request, welcome?.lent, adopted)
    const init = this.#desktop
      ? desktopInit(session.page!, session.resources, grant.token, this.#place(), session.tier!, session.services)
      : webInit(session.found!, grant.token, this.#place(), { tier: session.tier, request, services: session.services, path: session.path }, grant.window)
    this.#backend?.start()
    if (session.grants?.office) Launcher.#openOffice()
    if (this.#desktop && this.manager && !this.#seat && session.grants?.devices) sys().startDevices?.()
    this.#spawn({ ...init, name: this.#webName(init.name), ...this.#shown(grant.window) })
    this.#watchRemovable()
  }

  #watchRemovable(): void {
    const fs = this.session.grants?.fs
    if (fs !== true && !(fs && !Array.isArray(fs) && fs.places.includes('removable'))) return
    let known: readonly string[] = []
    const changed = (ids: string[]) => {
      const added = ids.filter((id) => !known.includes(id))
      const removed = known.filter((id) => !ids.includes(id))
      known = ids
      if (added.length || removed.length) this.#thread?.post({ type: 'fsroots', added, removed })
    }
    try {
      known = sys().watchRemovable?.(changed) ?? []
    } catch (error) {
      process.stderr.write(`acdev: removable drives: ${(error as Error).message}\n`)
    }
  }

  #webName(given: string): string {
    const { session } = this
    if (this.manager && session.lock) return session.confirm ? DevChannel.CONFIRM : DevChannel.LOCK
    if (this.manager && session.greeter) return DevChannel.GREETER
    if (session.instance !== undefined && session.found) return `${session.found.app.id}#${session.instance}`
    return given
  }

  static #openOffice(): void {
    const failed = sys().openOffice?.()
    if (failed) process.stderr.write(`acdev: office: ${failed}\n`)
  }

  #spawn(given: WebInit): void {
    const app = this.#desktop ? null : (this.session.found?.app.id ?? null)
    const state = this.#devState
    this.#devState = null
    const session = { own: this.session.own }
    const lock = this.session.lock ? { lock: true } : {}
    const services = this.#services
    const dev = this.#dev.prepare(given.name, app, given.app?.actions)
    const anchors = this.#desktop && this.#shell.anchors === true ? { anchors: true } : {}
    const opens = { opens: this.#desktop || this.#seat === null ? 'not-here' as const : this.session.found?.app.multiple === true ? true as const : 'needs-multiple' as const }
    const extra = { ...this.#backend?.init(), ...this.#port?.init(), ...anchors, ...opens, session, ...lock, ...(state ? { devState: state } : {}) }
    const init: WebInit = { ...given, services, ...dev, ...extra }
    const rpc = new Rpc((message) => thread.post(message))
    rpc.serve((service, method, args) => this.#serve(service, method, args, thread))
    const env = { ...Launcher.env(), ...(this.#shell.socketName && { WAYLAND_DISPLAY: this.#shell.socketName }) }
    const grants = this.#grants ?? this.session.grants ?? {} as WebGrants
    this.#storage.hold(grants.storage)
    const thread = sys().spawnWeb(init.name, init, this.session.heapMb ?? HEAP_MB, env, (message) => this.#fromPage(message, rpc), (code, reason) => {
      rpc.fail(Inspect.PAGE_GONE)
      if (this.#reloading) return this.#respawn()
      if (reason) process.stderr.write(`acdev: ${init.name} stopped: ${reason}\n`)
      this.#end(code, `the page ${init.name} stopped${reason ? `: ${reason}` : ''}`)
    }, grants)
    this.#rpc = rpc
    this.#thread = thread
    this.#init = init
    this.#port?.open((message) => thread.post(message))
    if (this.#desktop) this.#catchUp(thread)
  }

  #fromPage(message: unknown, rpc: Rpc): void {
    if (this.#dev.take(message)) return
    if (this.#port?.take(message)) return
    const call = message as { rpc?: string; id?: number; service?: string; method?: string; args?: unknown[] } | null
    if (!this.manager || call?.rpc !== 'call' || !call.service || !Object.hasOwn(this.#services, call.service)) return void rpc.receive(message)
    const { service, method = '' } = call
    this.#lent.call(service, method, call.args ?? [], (args) => this.manager!.call(service, method, args)).then(
      (value) => this.#thread?.post({ rpc: 'result', id: call.id, value }),
      (error: Error & { status?: number; code?: string }) => {
        const fields = { ...(error.status !== undefined && { status: error.status }), ...(error.code !== undefined && { code: error.code }) }
        this.#thread?.post({ rpc: 'result', id: call.id, error: { name: error.name ?? 'Error', message: error.message, fields } })
      },
    )
  }

  #serve(service: string, method: string, args: unknown[], thread: WebThreadHandle): unknown {
    const caller = { window: this.#window, desktop: this.#desktop, managed: this.manager !== null, opens: this.#seat?.opens !== undefined }
    switch (route(service, method, args, caller)) {
      case 'acknowledge':
        return undefined
      case 'title':
        this.#title = String(args[0] ?? '') || this.#title
        return undefined
      case 'menus':
        this.#menus = (Array.isArray(args[0]) ? args[0] : []) as WireMenu[]
        return this.#shell.setMenus?.(this.#window, JSON.stringify(this.#menus))
      case 'page':
        return this.#pages.call(method, args)
      case 'actions':
        return this.#dev.actionEvent(args[0])
      case 'open':
        return this.#seat!.opens!(service, method, args)
      case 'dialog':
        return askDialog(args[0], this.manager, (token, answer) => thread.answerDialog(token, answer))
      case 'close':
        void this.close(true)
        return true
      case 'requestClose':
        void this.close(false)
        return true
      case 'minimize':
        if (method === 'requestState' && args[0] !== 'minimized') throw unsupported(service, `${method}(${String(args[0])})`)
        return this.#rpc!.call('window', 'minimize')
      case 'frame':
        this.#frame = WindowFrames.kept(args[0])
        return undefined
      case 'reload':
        return this.#reload(args[0], args[1], BackendReload.ofPage(args[2]))
      case 'requestTaken':
        this.#init = { ...this.#init!, request: null }
        return undefined
      case 'serveScheme':
        return this.#serveScheme(args[0], args[1])
      case 'devreload':
        return void this.#devReload(false, true)
      case 'capabilities':
        return this.#capabilities(method, args)
      case 'panel':
        return this.#panels.call(method, args)
      case 'windows':
        return this.#windowsCall(method, args)
      case 'manager':
        if (service === 'window' && method === 'setTitle') this.#title = String(args[0] ?? '') || this.#title
        return this.manager!.call(service, method, args)
      case 'session':
        if (service === 'desktops' && method === 'list') return { desktops: [], current: '' }
        throw unsupported(service, method)
      case 'lock':
        if (!this.session.lock) throw unsupported(service, method)
        return this.#lock.answer(method, args)
      case 'wrapped':
        throw wrapped(service, method)
      case 'unsupported':
        throw unsupported(service, method)
    }
  }

  #serveScheme(name: unknown, standard: unknown): boolean {
    const served = ServedSchemes.added(this.#init!.schemes ?? [], name, standard)
    if (served) this.#init = { ...this.#init!, schemes: served }
    return served !== null
  }

  #reload(url: unknown, history: unknown, cause: ReloadCause): boolean {
    const given = url === undefined || url === null ? null : String(url)
    if (this.#closing || this.#reloading || (given !== null && !ServedSchemes.pageUrl(this.#init!.schemes ?? [], given))) return false
    if (given !== null) this.#init = { ...this.#init!, url: given }
    this.#init = { ...this.#init!, history: SessionHistory.kept(history) }
    this.#reloading = true
    this.#devtools.reloading(this.#init!.name)
    BackendReload.apply(this.#backend, cause)
    this.#keepShown()
    this.#thread?.terminate()
    return true
  }

  static #backendSame(data: unknown): boolean {
    return typeof data === 'object' && data !== null && (data as Record<string, unknown>)['backend'] === 'same'
  }

  async #devReload(hot: boolean, backendSame = false): Promise<void> {
    if (hot) return void this.#thread?.post({ type: 'devhot' })
    if (this.#closing || this.#reloading) return
    this.#devState = await this.#dev.snapshot()
    const fresh = this.#seat ? this.#seat.fresh() : !this.manager && this.session.found ? Launcher.#standaloneFresh(this.args) : null
    if (fresh) {
      this.#grants = fresh.grants
      this.#tier = fresh.tier
      const given = { tier: this.#tier, request: null, services: this.#seat ? this.#services : {} }
      this.#init = webInit(fresh.found, 0n, this.#place(), given, this.#window)
    }
    this.#reloading = true
    this.#devtools.reloading(this.#init!.name)
    if (!backendSame || !this.#backend?.running) void this.#backend?.restart(fresh?.found)
    this.#keepShown()
    this.#thread?.terminate()
  }

  static #standaloneFresh(args: LaunchArgs): Fresh | null {
    const session = standalone(args)
    return session.found && session.grants ? { found: session.found, grants: session.grants, tier: null } : null
  }

  #releaseShortcuts(): void {
    for (const [combo, scope] of this.#shortcuts.values()) {
      try {
        this.#shell.unshortcut?.(combo, scope, 0)
      } catch (error) {
        process.stderr.write(`acdev: releasing the shortcut ${combo} (${scope}): ${(error as Error).message}\n`)
      }
    }
    this.#shortcuts.clear()
  }

  #respawn(): void {
    this.#releaseShortcuts()
    this.#lent.releaseAll()
    this.#reloading = false
    const grant = this.#grant()
    const shown = this.#shown(grant.window)
    this.#keptHidden = null
    this.#spawn({ ...this.#init!, token: grant.token, ...this.#look, ...shown, ...(this.#frame && { frame: this.#frame }) })
  }

  #keepShown(): void {
    if (this.#desktop || !this.#seat) return
    const row = this.#shell.windows().find((r) => (r.window ?? r.id) === this.#window)
    this.#keptHidden = row ? row.hidden === true : null
  }

  #shown(window: number): { hidden: boolean } {
    if (this.#desktop) return { hidden: false }
    if (this.#keptHidden !== null) return { hidden: this.#keptHidden }
    const row = this.#shell.windows().find((r) => (r.window ?? r.id) === window)
    return { hidden: row ? row.hidden === true : this.#seat?.grant?.().hidden === true }
  }

  #capabilities(method: string, args: unknown[]): unknown {
    const declared = Object.keys(this.session.found?.app.capabilities ?? {})
    const status = (name: string) => {
      const state = declared.includes(name) ? 'available' : 'not-declared'
      return { name, kind: 'service', state, reason: state === 'available' ? '' : `not in the capabilities of ${this.session.label}`, optional: false }
    }
    return method === 'list' ? declared.map(status) : status(String(args[0]))
  }

  #windowsCall(method: string, args: unknown[]): unknown {
    const id = Number(args[0])
    const shell = this.#shell
    switch (method) {
      case 'close':
        shell.close(id)
        return true
      case 'kill':
        if (shell.kill) shell.kill(id)
        else shell.close(id)
        return true
      case 'focus':
        return shell.focus(id)
      case 'hide':
      case 'show':
        return shell.hide(id, method === 'hide')
      case 'setAside':
        return asked('setAside', this.#shell.setAside?.(id, args[1] === true), 'set_aside (acompositor_window_v1 before version 9')
      case 'setTopmost':
        return asked('setTopmost', this.#shell.setTopmost?.(id, args[1] === true), 'set_topmost (acompositor_window_v1 before version 10')
      case 'requestState':
        if (!STATES.includes(String(args[1]))) throw refused(`no window state ${String(args[1])} (${STATES.join(', ')})`)
        if (!shell.setState) throw unsupported('windows', method)
        return shell.setState(id, String(args[1]) as WindowState)
      case 'screenshot':
        if (wantsData(args[0])) return shotData(args[0], (options) => this.#screenshotTo(options) as Promise<ShotSize>)
        return this.#screenshotTo(args[0])
      case 'animate':
        return shell.animate?.(id, (args[1] ?? {}) as object)
      case 'stats':
        return shell.stats?.() ?? {}
      case 'shortcut':
      case 'unshortcut': {
        const call = method === 'shortcut' ? shell.shortcut : shell.unshortcut
        if (!call) throw unsupported('windows', method)
        const combo = String(args[0])
        const scope = String(args[1] ?? 'desktop')
        const done = call.call(shell, combo, scope, 0)
        if (method === 'shortcut') this.#shortcuts.set(`${scope} ${combo}`, [combo, scope])
        else this.#shortcuts.delete(`${scope} ${combo}`)
        return done
      }
      case 'place': {
        const [x, y, width, height] = rect(args[1])
        return shell.place(id, x, y, width, height)
      }
      case 'addDesk':
      case 'showDesk':
      case 'removeDesk':
      case 'moveToDesk': {
        const call = shell[method]
        if (!call) throw unsupported('windows', method)
        return (call as (...numbers: number[]) => unknown).call(shell, ...args.map(Number))
      }
      case 'setWallpaper':
        return this.#setWallpaper(args[0])
      case 'launch':
        if (this.manager) return this.manager.call('launch', 'start', args)
        break
      case 'invokeMenu':
      case 'answerDialog':
        if (this.manager) return this.manager.call('windows', method, args)
    }
    throw unsupported('windows', method)
  }

  #screenshotTo(options: unknown): Promise<unknown> {
    return this.manager ? this.manager.call('windows', 'screenshot', [options]) : this.#screenshot(options)
  }

  async #screenshot(given: unknown): Promise<{ path: string; width: number; height: number }> {
    const { screen, window, path } = (given ?? {}) as { screen?: unknown; window?: unknown; path?: unknown }
    if (window !== undefined && window !== null) throw unsupported('windows', 'screenshot of one window')
    if (screen !== undefined && screen !== null && screen !== 0) throw unsupported('windows', `screenshot of screen ${String(screen)}`)
    if (path !== undefined && path !== null && (typeof path !== 'string' || !path.startsWith('/'))) throw refused('windows.screenshot: path is an absolute path')
    const file = typeof path === 'string' ? path : screenshotFile()
    const { width, height } = await this.#shell.screenshot(file)
    return { path: file, width, height }
  }

  #setWallpaper(given: unknown): unknown {
    if (!this.#desktop || !this.#shell.setWallpaper) throw unsupported('windows', 'setWallpaper')
    const { color, image } = wallpaperOf(given)
    return image === undefined ? this.#shell.setWallpaper(color) : this.#shell.setWallpaper(color, image)
  }

  async close(force: boolean): Promise<boolean> {
    if (this.#closing || this.#ended !== null) return true
    const rpc = this.#rpc
    if (!force && rpc) {
      const allow = await this.#beforeClose.wait(() => rpc.call('window', 'beforeclose'), CLOSE_WAIT_MS)
      if (this.#closing || this.#ended !== null) return true
      if (!allow) return false
    }
    this.#closing = true
    this.#thread?.terminate()
    this.#end(0, force ? 'closed' : 'closed after beforeclose')
    return true
  }

  static env(): Record<string, string> {
    const keep = /^(ACDE_|XDG_|LANG$|LC_|LANGUAGE$|HOME$|USER$|DBUS_SESSION_BUS_ADDRESS$|RUST_LOG$|TZ$|PATH$|RUST_BACKTRACE$)/
    return Object.fromEntries(
      Object.entries(process.env).filter((entry): entry is [string, string] => keep.test(entry[0]) && entry[1] !== undefined && entry[0] !== 'ACDE_MANAGER_FD'),
    )
  }

  #notified(): void {
    this.#trace?.notified()
    this.#wake?.()
  }

  #end(code: number, reason: string): void {
    if (this.#ended === null) this.#trace?.ended(code, reason)
    this.#ended ??= code
    this.#beforeClose.cancel()
    this.#wake?.()
  }

  #shellEvents(): void {
    for (const event of this.#shell.pump()) {
      if (STOP.has(event.type)) this.#end(0, `the shell sent ${event.type}`)
      else if (event.type === 'windowcloserequest') void this.close(false)
      else if (event.type === 'devrequest') void this.#dev.request(String(event['key'] ?? ''))
      else if (event.type === 'devtools') this.#devtools.pressed()
      else if (!this.#desktop && (event.type === 'menuselect' || event.type === 'shortcut')) this.#appKey(event)
      else if (event.type === 'devreload') void this.#devReload(event['title'] === 'hot', Launcher.#backendSame(event['data']))
      else if (event.type === 'devbuild') this.#dev.built(event, Log.clock())
      else if (this.#desktop && !this.#panels.placed(event)) this.#toDesktop(this.#snapshots.toDesktop(event))
    }
    this.#walls.check()
  }

  #toDesktop(event: ShellEvent): void {
    if (this.#thread && !this.#reloading) return void this.#thread.post(event)
    const folded = WindowSnapshots.FOLDED.has(event.type)
    if (folded && (this.#replays || this.#reloading)) return
    this.#held.push(event)
  }

  #catchUp(thread: WebThreadHandle): void {
    const replayed = this.#replays ? this.#snapshots.replay() : []
    if (!this.#replays) this.#snapshots.clear()
    for (const event of [...replayed, ...this.#held.splice(0)]) thread.post(event)
  }

  #invokeMenu(menu: unknown, item: unknown, user: boolean): void {
    if (user && pastesFromMenu(this.#menus, menu, item, sys().platform === 'darwin')) this.#thread?.paste()
    else if (user) this.#thread?.activate()
    void this.#rpc?.call('window', 'menu', [menu, item]).catch(() => undefined)
  }

  #appKey(event: ShellEvent): void {
    const title = event['title']
    if (event.type === 'menuselect') return this.#invokeMenu(event['key'], title, true)
    if (title !== 'app') return
    this.#thread?.activate()
    this.#thread?.post(event)
  }

  #managerEvents(): void {
    for (const event of this.manager?.pump() ?? []) {
      if (event.type === 'managerclosed') this.#end(0, 'the manager closed the channel')
      else if (event.type === 'services') this.#replaceServices(event['services'] as Readonly<Record<string, ServiceShape>> | undefined)
      else if (event.type === 'devrequest') void this.#dev.request(String(event['key'] ?? ''))
      else if (event.type === 'devreload') void this.#devReload(event['hot'] === true, event['backend'] === false)
      else if (event.type === 'invoke') { const message = this.#lent.invoke(event); if (message) this.#thread?.post(message) }
      else if (event.type === 'request' && !this.#desktop) this.#deliver(event)
      else if (event.type === 'lend' && !this.#desktop && this.#seat) this.#thread?.post({ type: 'fsroots', added: [String(event['name'] ?? '')], removed: [] })
      else if (event.type === 'lend' && !this.#desktop) this.#lending.lend([event as unknown as Lent], event['fds'])
      else if (event.type === 'unlend' && !this.#desktop) this.#lending.unlend(String(event['name'] ?? ''))
      else if (event.type === 'visibility' && !this.#desktop) void this.#rpc?.call('window', 'visible', [event['visible'] === true]).catch(() => undefined)
      else if (event.type === 'menuinvoke' && !this.#desktop) this.#invokeMenu(event['menu'], event['item'], event['user'] === true)
      else if (APP_PAGE_EVENTS.has(event.type) && !this.#desktop) this.#thread?.post(event)
      else if (this.#desktop) this.#toDesktop(this.#snapshots.toDesktop(event as ShellEvent))
    }
  }

  #replaceServices(services: Readonly<Record<string, ServiceShape>> | undefined): void {
    this.#services = services ?? {}
    this.#thread?.post({ type: 'services', services: this.#services })
  }

  async #devOpen({ name, path, url }: DevOpen): Promise<DevOpened> {
    const app = this.#desktop ? null : this.session.found?.app
    if (!app) throw new Error(`open: ${DevChannel.SINGLE}`)
    if (name !== null && name !== app.id && name !== app.label) return { ok: false, text: `open: ${DevChannel.SINGLE}; this one runs ${app.id}` }
    const request = path !== null ? this.#lending.openPath(path) : url !== null ? { kind: 'open-link', url } : null
    if (!request) return { ok: true, text: `opened ${app.id} (it was running)`, app: app.id }
    await this.#rpc?.call('window', 'request', [request])
    return { ok: true, text: `${app.id} was asked to open ${path ?? url}`, app: app.id }
  }

  #deliver(event: ManagerEvent): void {
    this.deliver(this.#seat ? ((event['request'] as Record<string, unknown> | undefined) ?? null) : this.#lending.request(event))
  }

  deliver(request: Record<string, unknown> | null): void {
    void this.#rpc?.call('window', 'request', [request]).catch(() => undefined)
  }

  tell(event: Record<string, unknown> & { type: string }): void {
    if (!this.#reloading) this.#thread?.post(event)
  }

  page(): { window: number; rpc: Rpc | null; record: { kind: 'web'; app: string | null; title: string | null } } {
    return { window: this.#window, rpc: this.#rpc, record: { kind: 'web', app: this.session.found?.app.id ?? null, title: this.#title } }
  }

  devAnswer(request: Record<string, unknown>): Promise<unknown> {
    return this.#dev.answer(request as Parameters<DevChannel['answer']>[0])
  }

  async run(): Promise<number> {
    if (!this.#seat) this.#own()
    this.#trace?.start()
    while (this.#ended === null) {
      this.#trace?.woke()
      this.#shellEvents()
      this.#managerEvents()
      if (this.#ended !== null) break
      await new Promise<void>((wake) => {
        this.#wake = wake
      })
    }
    this.#trace?.left(this.#ended)
    try {
      await this.#dev.settle(Launcher.DEV_SETTLE_MS)
      this.#port?.close()
      await this.#backend?.close()
      if (!this.#seat) await SharedBackend.stopAll()
    } finally {
      this.#storage.release()
    }
    return this.#ended
  }

  #own(): void {
    for (const signal of Launcher.SIGNALS) onceSignal(signal, () => this.#end(0, `signal ${signal}`))
    if (this.args.shot) this.#shoot(this.args.shot).catch((error: Error) => process.stderr.write(`acdev: screenshot: ${error.message}\n`))
    if (this.args.seconds !== null) setTimeout(() => this.#end(0, `--seconds ${this.args.seconds} passed`), this.args.seconds * 1000)
  }

  async #shoot(file: string): Promise<void> {
    await new Promise((later) => setTimeout(later, this.args.shotAfterMs))
    const { width, height } = await this.#shell.screenshot(file)
    process.stderr.write(`acdev: screenshot ${width}x${height} -> ${file}\n`)
  }
}

export default async function launch(natives: LauncherNatives): Promise<void> {
  installCore(globalThis, natives.host, { nodeTimers: true })
  bindNatives(natives)
  try {
    const args = LaunchArgs.parse(process.argv)
    const manager = process.env['ACDE_MANAGER_FD'] && natives.native.Manager ? rejectingCalls(natives.native.Manager.connect()) : null
    if (args.kind === 'service') {
      if (!manager) throw new Error('service needs the session manager (ACDE_MANAGER_FD)')
      if (manager.welcome.kind !== 'service') throw new Error(`the session manager started this process as ${manager.welcome.kind}, not service`)
      const host = new ServiceHost(manager, manager.welcome, natives.native as unknown as Record<string, unknown>)
      await host.start()
      process.exit(await host.run())
    }
    if (manager && args.kind === 'lock') throw new Error('lock is the lock page preview of acdev dev; in a session the manager opens the lock page')
    if (!manager && args.kind === 'desktop') process.exit(await localDesktop(args, Launcher.localParts(natives, args)))
    if (!manager && args.kind === 'app') process.exit(await singleApp(args, Launcher.singleParts(natives, args), () => standalone(args)))
    const session = manager ? sessionOf(manager.welcome, args.kind as 'app' | 'desktop') : standalone(args)
    const launcher = new Launcher(natives, session, manager, args)
    launcher.start()
    process.exit(await launcher.run())
  } catch (error) {
    process.stderr.write(`acdev: ${(error as Error).message}\n`)
    process.exit(2)
  }
}
