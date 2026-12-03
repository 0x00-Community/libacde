import type { ShellEvent } from '../app/events'
import type { Found } from '../app/app'
import { sessionOf, windowGrant, type Session, type Welcome } from '../manager/manager'
import type { GrantOptions, LauncherShell } from '../shell'
import type { WebGrants } from '../../../page/src/sys/natives'
import type { WebTier } from '../../../page/src/contract'
import type { Rpc } from '../../../page/src/rpc'
import type { NativeDevTools } from '../dev/devtools'
import { process } from '../../../page/src/sys/process'
import { settings, type RuntimeSettings } from '../../../page/src/sys/settings'
import { ShellHub, type ShellView } from './hub'
import { LocalLink, badRequest, forbidden, notFound, refusal, unsupported, type Peer, type PeerSide } from './link'
import { LocalRegistry, type LocalApp } from './registry'
import { DESKTOP_SUFFIX, DIRECTORY, LocalOpener, SCHEME_HANDLER, UNKNOWN, type Chosen, type Native } from './open'
import { LocalServices } from './services'
import { LocalGrants, declares } from './grants'
import { sys } from '../../../page/src/sys/natives'
import { DesktopBackend, type DesktopBackendOptions } from './backend'
import { SharedBackend, type BackendHost } from '../backend/backend'
import { BackendCallsHost, hostChoose, hostMessageBox } from '../backend/calls'
import { SessionAppearance, checkLockLook, checkThemes, type AppearanceStore } from './appearance'
import type { AppearancePortal } from '../app/appearance'
import { LocalWallpapers, type WallpaperAsk, type WallpaperPage } from './wallpapers'
import { stat } from '../../../page/src/sys/fs'
import { homedir } from '../../../page/src/sys/os'
import { basename } from '../../../page/src/sys/path'
import { PageSource } from '../../../page/src/page'
import { HostStrings, SessionLanguage } from '../../../page/src/language'
import { SessionDevTools } from './dev/devtools'
import { gatherPages, gatherWebs } from './dev/gather'
import { HostOperations } from './dev/operate'

export interface SeatedPage {
  readonly window: number
  readonly rpc: Rpc | null
  readonly record: { readonly kind: 'web'; readonly app: string | null; readonly title: string | null }
}

export interface SessionWindows {
  web(window: number): Rpc | null
  record(window: number): SeatedPage['record'] | null
  close(window: number): Promise<unknown>
  records(): readonly number[]
  ref(window: number): string | null
}

export interface Seat {
  readonly shell: LauncherShell
  readonly devtools: NativeDevTools | undefined
  readonly grant: (() => GrantOptions) | null
  readonly windows: SessionWindows
  readonly appearance?: AppearancePortal
  readonly backend?: BackendHost
  fresh(): Fresh | null
}

export interface Fresh {
  readonly found: Found
  readonly grants: WebGrants
  readonly tier: WebTier | null
}

export interface SeatedLauncher {
  start(): void
  run(): Promise<number>
  close(force: boolean): Promise<boolean>
  devAnswer(request: Record<string, unknown>): Promise<unknown>
  page(): SeatedPage
}

export interface ServiceRunner {
  start(): Promise<void>
  run(): Promise<number>
}

export interface LocalHost {
  readonly shell: LauncherShell
  readonly opener?: LocalOpener
  openDefault?(path: string): Promise<void>
  readonly devtools?: NativeDevTools
  readonly registry: LocalRegistry
  launcher(session: Session, link: LocalLink, seat: Seat): SeatedLauncher
  service(link: LocalLink, welcome: Welcome, generation: number): ServiceRunner
  rescan(): LocalRegistry
  /** how the desktop backend is started (tests give fake processes) */
  readonly desktopBackend?: Pick<DesktopBackendOptions, 'processes' | 'bun' | 'env' | 'settings' | 'runtimeDir'>
  readonly appearanceStore?: AppearanceStore
  readonly settings?: RuntimeSettings
  readonly nativeAppearance?: AppearancePortal
}

interface Placing {
  readonly size: readonly [number, number] | null
  readonly parent: number | null
  readonly modal: boolean
  readonly hidden?: boolean
  /** the page the new window opens at instead of the app's entry */
  readonly path?: string
}

interface Running {
  readonly peer: Peer
  readonly link: LocalLink
  readonly view: ShellView
  readonly launcher: SeatedLauncher
  readonly app: LocalApp | null
  window: number
  title: string
  menus: unknown
  web: string
}

const SERVICE_READY_MS = 5000
const WEB_SCHEMES: ReadonlySet<string> = new Set(['http', 'https'])
export class LocalSession implements PeerSide {
  readonly hub: ShellHub
  #registry: LocalRegistry
  readonly #running: Running[] = []
  readonly #services = new LocalServices({
    next: () => ++this.#next,
    app: (id) => this.#registry.app(id),
    pageLink: (page) => this.#recordOf(page)?.link ?? null,
    shapesChanged: () => this.#tellShapes(),
  })
  readonly #grants = new LocalGrants(() => this.#registry, this.#services, () => this.#backend.up, () => this.host.settings ?? settings())
  readonly #operations = new HostOperations({
    declares: (app, action) => this.#registry.app(app)?.app.actions?.some((declared) => declared.name === action) === true,
    page: (app) => {
      if (!this.#byWeb(app)) this.#start(this.#registry.app(app)!, null, false)
      return this.#byWeb(app)!.link
    },
  })
  readonly #backend: DesktopBackend
  readonly #appearance: SessionAppearance
  readonly #wallpapers: LocalWallpapers
  readonly #wallpaperPeers = new Map<number, () => void>()
  #generation = 0
  readonly #instances = new Map<string, number>()
  #desktop: Running | null = null
  readonly #refs = new Map<number, string>()
  readonly #places = new Map<number, readonly [number, number, number, number]>()
  readonly #devtools: SessionDevTools
  readonly #lentFolders = new Map<number, Map<string, string>>()
  readonly #backendHosts = new Map<string, BackendHost>()
  readonly #runningApps = new Set<string>()
  readonly #hostOpens: string[] = []
  #desktopShown = false
  #nextRef = 1
  #next = 0
  readonly windows: SessionWindows = {
    web: (window) => this.#ownerOf(window)?.launcher.page().rpc ?? null,
    record: (window) => {
      const owner = this.#ownerOf(window)
      return owner ? { kind: 'web', app: owner.app?.app.id ?? null, title: owner.app ? owner.title : null } : null
    },
    close: (window) => this.#ownerOf(window)?.launcher.close(false) ?? Promise.resolve(this.host.shell.close(window)),
    records: () => this.#all().map((r) => r.launcher.page().window),
    ref: (window) => {
      if (window === 0 || window === this.#desktop?.window) return 'w0'
      let ref = this.#refs.get(window)
      if (!ref) this.#refs.set(window, (ref = `w${this.#nextRef++}`))
      return ref
    },
  }
  #ended: ((code: number) => void) | null = null
  #ending = false

  constructor(readonly host: LocalHost) {
    this.#registry = host.registry
    this.#devtools = new SessionDevTools(host.devtools)
    const log = (line: string) => void process.stderr.write(`acdev: ${line}\n`)
    this.#appearance = new SessionAppearance(host.appearanceStore ?? null, host.nativeAppearance, log, () => host.shell.outputs?.()[0] ?? null)
    this.#wallpapers = new LocalWallpapers({
      outputs: () => host.shell.outputs?.() ?? [],
      files: {
        realpath: (path) => {
          try {
            return sys().realpath(path)
          } catch {
            return null
          }
        },
        isDirectory: (path) => stat(path)?.isDirectory === true,
        isFile: (path) => stat(path)?.isFile === true,
      },
      home: process.env['HOME'] || homedir(),
      trusted: () => {
        const dir = this.#registry.desktop.package.dir
        try {
          return [sys().realpath(dir)]
        } catch {
          return [dir]
        }
      },
      start: (ask, ready, ended) => this.#startWallpaper(ask, ready, ended),
      inks: (path, areas) => {
        const read = sys().imageInks
        return read ? read(path, areas) : Promise.reject(refusal(501, 'unsupported', 'backend.setWallImage: this runtime cannot read pictures'))
      },
      toned: (output, tone) => this.#appearance.wallTone(output, tone),
      tell: (event) => this.#backend.tell(event),
    })
    this.#backend = new DesktopBackend({
      target: () => ({ dir: this.#registry.desktop.package.dir, program: this.#registry.desktop.desktop.backend?.program ?? null }),
      changed: (up) => this.#tellBackend(up),
      log,
      calls: new Map<string, (args: readonly unknown[]) => unknown>([
        ['backend.setAppearance', (args) => this.#appearance.set(args[0])],
        ['backend.setThemes', (args) => checkThemes(args[0])],
        ['backend.setLockLook', (args) => checkLockLook(args[0])],
        ['backend.openWallpaper', (args) => this.#wallpapers.open(args[0])],
        ['backend.closeWallpaper', (args) => this.#wallpapers.close(args[0])],
        ['backend.pauseWallpaper', (args) => this.#wallpapers.pause(args[0])],
        ['backend.setWallpaperWindow', (args) => this.#wallpapers.window(args[0])],
        ['backend.setWallImage', (args) => this.#wallpapers.image(args[0])],
      ]),
      ...(host.settings && { settings: host.settings }),
      ...host.desktopBackend,
    })
    this.hub = new ShellHub(host.shell, (event, owner) => this.#route(event, owner), {
      ask: (window) => this.#closeApp(window, false),
      force: (window) => this.#closeApp(window, true),
    })
    for (const line of this.#registry.refused) process.stderr.write(`acdev: ${line}\n`)
  }

  get registry(): LocalRegistry {
    return this.#registry
  }

  #peer(kind: Peer['kind'], app: string | null, service: string | null, instance = 0): Peer {
    return { id: ++this.#next, kind, app, service, instance }
  }

  async run(): Promise<number> {
    const done = new Promise<number>((resolve) => {
      this.#ended = resolve
    })
    this.#backend.start()
    await this.#startServices()
    this.#startDesktop()
    const code = await done
    await this.#shutdown()
    return code
  }

  end(code: number): void {
    const ended = this.#ended
    this.#ended = null
    ended?.(code)
  }

  async #startServices(): Promise<void> {
    const started = this.#registry.desktop.services.map(async (spec) => {
      const peer = this.#peer('service', null, spec.grant.name)
      const welcome = this.#grants.serviceWelcome(spec)
      const role = spec.grant.backend
      const { desktop, package: pkg } = this.#registry.desktop
      const who = { kind: 'service', desktop: desktop.id, package: pkg.name, name: spec.grant.name, pid: process.pid } as const
      const link = new LocalLink(welcome, peer, this, role === undefined ? undefined : () => this.#backend.connect(role, who, peer.id))
      const runner = this.host.service(link, welcome, this.#generation)
      let ended: () => void = () => {}
      this.#services.running.set(spec.grant.name, { peer, link, spec, ended: new Promise<void>((done) => (ended = done)) })
      const gone = (error?: Error) => {
        if (error) process.stderr.write(`acdev: service ${spec.grant.name}: ${error.message}\n`)
        this.#backend.forget(peer.id)
        this.#services.gone(peer)
        ended()
      }
      try {
        await runner.start()
      } catch (error) {
        return gone(error as Error)
      }
      void runner.run().then(() => gone(), (error: Error) => gone(error))
    })
    const late = new Promise<void>((done) => setTimeout(done, SERVICE_READY_MS))
    await Promise.race([Promise.allSettled(started), late])
  }

  #startDesktop(): void {
    const { desktop } = this.#registry
    const peer = this.#peer('desktop', null, null)
    const welcome = this.#grants.desktopWelcome()
    const link = new LocalLink(welcome, peer, this)
    const view = this.hub.view()
    const seat: Seat = {
      shell: view.shell, devtools: this.#devtools.for(peer.id), grant: null, windows: this.windows,
      appearance: this.#appearance.portalFor(peer.id), fresh: () => null,
    }
    const launcher = this.host.launcher(sessionOf(welcome, 'desktop'), link, seat)
    const running: Running = { peer, link, view, launcher, app: null, window: 0, title: desktop.desktop.name, menus: null, web: 'desktop' }
    this.#desktop = running
    launcher.start()
    running.window = [...view.windows][0] ?? 0
    void launcher.run().then(
      (code) => this.end(code),
      (error: Error) => {
        process.stderr.write(`acdev: desktop: ${error.message}\n`)
        this.end(1)
      },
    )
  }

  async #shutdown(): Promise<void> {
    this.#ending = true
    this.#wallpapers.closeAll()
    await Promise.allSettled(this.#apps().map((r) => r.launcher.close(true)))
    await SharedBackend.stopAll()
    for (const { link } of this.#services.running.values()) link.close()
    this.#desktop?.link.close()
    await this.#backend.stop()
  }

  #apps(): Running[] {
    return this.#running.filter((r) => r.app !== null)
  }

  #all(): Running[] {
    return [this.#desktop, ...this.#apps()].filter((r): r is Running => r !== null)
  }

  #closeApp(window: number, force: boolean): boolean {
    const owner = this.#ownerOf(window)
    if (!owner?.app) return false
    void owner.launcher.close(force)
    return true
  }

  #ownerOf(window: number): Running | null {
    return this.#all().find((r) => r.window === window || r.view.windows.has(window)) ?? null
  }

  /** the desktop backend came up or went away: services with a backend role hear it (acdes: `{type: 'backend', up}`) */
  #tellBackend(up: boolean): void {
    for (const { link, spec } of this.#services.running.values()) if (spec.grant.backend !== undefined) link.push({ type: 'backend', up })
  }

  #tellShapes(): void {
    const desktop = this.#desktop
    if (desktop) desktop.link.push({ type: 'services', services: this.#services.shapes('desktop', null) })
    for (const running of this.#apps()) {
      if ((running.app!.app.services ?? []).length) running.link.push({ type: 'services', services: this.#services.shapes('app', running.app) })
    }
  }

  #toDesktop(event: Record<string, unknown> & { type: string }): void {
    this.#desktop?.link.push(event)
  }

  #route(event: ShellEvent, owner: ShellView | null): void {
    if ((event.type === 'windowgone' || event.type === 'windowgeometry') && typeof event.window === 'number') {
      const { x, y, width, height } = event as { x?: unknown; y?: unknown; width?: unknown; height?: unknown }
      const rect = [x, y, width, height]
      const normal = event.type === 'windowgone' || this.host.shell.windows().find((r) => (r.window ?? r.id) === event.window)?.state === 'normal'
      if (normal && rect.every((n) => typeof n === 'number' && Number.isFinite(n))) this.#places.set(event.window, rect as [number, number, number, number])
      if (event.type === 'windowgone') return
    }
    switch (event.type) {
      case 'devrequest':
        return void this.#devRequest(String(event['key'] ?? ''))
      case 'devreload':
        return this.#devReload(event)
      case 'devbuild':
        return this.#devBuild(event)
      case 'hostopen':
        return this.#hostOpen(event['files'])
      case 'quit':
      case 'close':
      case 'exit':
        return this.end(0)
      case 'devtools':
        return (owner ?? this.#desktop?.view)?.push(event)
      case 'windowcloserequest':
      case 'menuselect':
        return (owner ?? this.#desktop?.view)?.push(event)
      case 'shortcut': {
        const scope = event['title']
        if (scope === 'app' && owner && owner !== this.#desktop?.view) return owner.push(event)
        return this.#desktop?.view.push(event)
      }
    }
    this.#desktop?.view.push(event)
  }

  #devReload(event: ShellEvent): void {
    const app = typeof event['key'] === 'string' ? event['key'] : null
    this.#registry = this.host.rescan()
    if (app !== null) {
      for (const target of this.#apps().filter((r) => r.app!.app.id === app)) target.view.push(event)
      return
    }
    void this.#restartServices().then(() => this.#desktop?.view.push(event))
  }

  #devBuild(event: ShellEvent): void {
    const app = typeof event['key'] === 'string' ? event['key'] : null
    const running = app === null ? [] : this.#apps().filter((r) => r.app!.app.id === app)
    for (const target of running.length ? running : [this.#desktop]) target?.view.push(event)
  }

  async #restartServices(): Promise<void> {
    await this.#backend.reload()
    const old = [...this.#services.running.values()]
    for (const service of old) service.link.close()
    await Promise.all(old.map((service) => service.ended))
    this.#generation++
    await this.#startServices()
  }

  #byWeb(name: unknown): Running | null {
    if (name === undefined || name === null || name === '' || name === 'desktop') return this.#desktop
    const wanted = String(name)
    return this.#all().find((r) => r.web === wanted)
      ?? this.#apps().filter((r) => r.app!.app.id === wanted).sort((a, b) => a.peer.instance - b.peer.instance)[0]
      ?? null
  }

  #focused(): Running | null {
    const row = this.host.shell.windows().find((r) => r.focus)
    const window = row ? (row.window ?? row.id) : null
    return this.#apps().find((r) => window !== null && r.view.windows.has(window)) ?? this.#desktop
  }

  #answerOpen(request: Record<string, unknown>): unknown {
    const text = (value: unknown) => (typeof value === 'string' && value !== '' ? value : null)
    const name = text(request['name'])
    const path = text(request['path'])
    const url = text(request['url'])
    if ((request['name'] !== undefined && name === null) || (request['path'] !== undefined && path === null) || (request['url'] !== undefined && url === null)) {
      return { ok: false, text: 'open: name, path and url are non-empty strings' }
    }
    if (path !== null && url !== null) return { ok: false, text: 'open: give a path or a url, not both' }
    if (path === null && url === null && name === null) return { ok: false, text: 'open: give name, path or url' }
    try {
      if (url !== null) {
        if (!/^https?:/i.test(url)) return { ok: false, text: `open: ${url}: only http and https links open here` }
        return this.#openLink(url, name === null ? null : (this.#registry.byName(name)?.app.id ?? name), false, true).then(
          (opened) => {
            const { app, id } = opened as { app?: string; id?: string | null }
            const by = app ?? id ?? null
            return { ok: true, text: `opened ${url} with ${by ?? 'the system'}`, app: by }
          },
          (error: Error) => ({ ok: false, text: `open: ${error.message}` }),
        )
      }
      if (path !== null) {
        if (!path.startsWith('/') || !this.host.opener?.files.exists(path)) return { ok: false, text: `open: ${path} is not an absolute path that exists` }
        const target = name === null ? null : name.endsWith(DESKTOP_SUFFIX) ? name : (this.#registry.byName(name)?.app.id ?? name)
        return this.#openFile(path, target, false, true, null).then(
          (opened) => ({ ok: true, text: `opened ${path} with ${(opened as { id?: string }).id ?? 'the system'}`, app: (opened as { id?: string }).id }),
          (error: Error) => ({ ok: false, text: `open: ${error.message}` }),
        )
      }
      const app = this.#registry.byName(name!)
      if (!app) return { ok: false, text: `open: no app ${name} (apps: ${this.#registry.apps.map((a) => a.app.id).join(', ') || 'none'})` }
      this.#start(app, null, false)
      return { ok: true, text: `opened ${app.app.id}`, app: app.app.id }
    } catch (error) {
      return { ok: false, text: `open: ${(error as Error).message}` }
    }
  }

  #hostOpen(files: unknown): void {
    const paths = Array.isArray(files) ? files.filter((file): file is string => typeof file === 'string' && file.startsWith('/')) : []
    this.#hostOpens.push(...paths)
    if (this.#desktopShown) this.#openHostFiles()
  }

  #desktopOnScreen(): void {
    if (this.#desktopShown) return
    this.#desktopShown = true
    this.#openHostFiles()
  }

  #openHostFiles(): void {
    for (const path of this.#hostOpens.splice(0)) {
      this.#openFromHost(path).then(
        (opened) => process.stderr.write(`acdev: the system opened ${path} with ${(opened as { id?: string | null }).id ?? 'nothing'}\n`),
        (error: Error) => {
          process.stderr.write(`acdev: the system opened ${path}, which nothing here opens: ${error.message}\n`)
          this.#cannotOpen(path)
        },
      )
    }
  }

  async #openFromHost(path: string): Promise<unknown> {
    const opener = this.#opener()
    if (opener.mimeOf(path) === DIRECTORY) {
      const chosen = this.#chosen(DIRECTORY, [])
      const app = chosen?.kind === 'acde' ? this.#registry.app(chosen.app) : undefined
      if (app && declares(app, 'fs')) return this.#start(app, { kind: 'open-folder' }, false, path)
    }
    return this.#openFile(path, null, false, false, null)
  }

  #cannotOpen(path: string): void {
    const strings = HostStrings.of(SessionLanguage.of(process.env, sys().languages()).language)
    const title = strings.noApp.replace('{name}', basename(path))
    this.#toDesktop({ type: 'notification', window: 0, app: null, label: this.#registry.desktop.desktop.name, title, body: path, icon: '', tag: '' })
  }

  async #devRequest(line: string): Promise<void> {
    let id: number | null = null
    let request: Record<string, unknown>
    try {
      request = JSON.parse(line) as Record<string, unknown>
      id = typeof request['id'] === 'number' ? request['id'] : null
    } catch {
      return
    }
    const respond = (ok: boolean, payload: string) => {
      if (id !== null) this.host.shell.devRespond?.(id, ok, payload)
    }
    const op = String(request['op'] ?? '')
    try {
      if (op === 'webs') return respond(true, JSON.stringify(await gatherWebs(this.#all())))
      if ((op === 'console' || op === 'network') && request['pages'] === true) return respond(true, JSON.stringify(await gatherPages(this.#all(), request)))
      if (op === 'action') {
        const update = (given: object) => void (id !== null && this.host.shell.devUpdate?.(id, JSON.stringify(given)))
        return respond(true, JSON.stringify(await this.#operations.request(request, update)))
      }
      if (op === 'open') return respond(true, JSON.stringify(await this.#answerOpen(request)))
      const target = op === 'snapshot' && request['web'] === undefined ? this.#focused() : this.#byWeb(request['web'])
      if (!target) {
        const known = [this.#desktop, ...this.#apps()].filter(Boolean).map((r) => r!.web).join(', ')
        throw notFound(`no web ${String(request['web'])} (webs: ${known}; a web name, an app id or desktop)`)
      }
      target.view.push({ type: 'devrequest', key: line })
    } catch (error) {
      respond(false, (error as Error).message)
    }
  }

  call(peer: Peer, service: string, method: string, args: readonly unknown[]): Promise<unknown> {
    try {
      const wallpaper = this.#wallpaperPeers.get(peer.id)
      if (wallpaper) return Promise.resolve(this.#answerWallpaper(wallpaper, service, method))
      if (peer.kind === 'service') {
        this.#grants.serviceMay(peer, service, method)
        return Promise.resolve(this.#answer(peer, service, method, args))
      }
      if (this.#grants.admit(peer, service, method, args) === 'service') return this.#services.call(peer, service, method, args)
      return Promise.resolve(this.#answer(peer, service, method, args))
    } catch (error) {
      return Promise.reject(error as Error)
    }
  }

  #answerWallpaper(ready: () => void, service: string, method: string): null {
    const call = `${service}.${method}`
    if (call === 'window.ready') ready()
    if (call === 'window.ready' || call === 'page.shown' || call === 'window.setTitle') return null
    throw forbidden(`${call}: a wallpaper page has no acde: modules`)
  }

  #startWallpaper(ask: WallpaperAsk, ready: () => void, ended: () => void): WallpaperPage {
    const name = `backend:${ask.id}`
    const instance = (this.#instances.get(name) ?? 0) + 1
    this.#instances.set(name, instance)
    const peer = this.#peer('app', name, null, instance)
    const welcome = this.#grants.wallpaperWelcome(ask, instance)
    const window = { kind: 'window' as const, id: ask.id, instance, pid: process.pid }
    const link = new LocalLink(welcome, peer, this, () => this.#backend.connect('window', window, peer.id))
    const view = this.hub.view()
    const seat: Seat = {
      shell: view.shell, devtools: this.#devtools.for(peer.id), grant: () => ({ background: true }), windows: this.windows,
      appearance: this.#appearance.portalFor(peer.id), fresh: () => null,
    }
    const launcher = this.host.launcher(sessionOf(welcome, 'app'), link, seat)
    this.#wallpaperPeers.set(peer.id, ready)
    const gone = () => {
      if (!this.#wallpaperPeers.delete(peer.id)) return
      this.#appearance.forget(peer.id)
      this.#backend.forget(peer.id)
      link.close()
      view.releaseAll()
      this.#devtools.forget(peer.id)
      ended()
    }
    try {
      launcher.start()
    } catch (error) {
      gone()
      throw refusal(503, 'unavailable', `${ask.id}: ${(error as Error).message}`)
    }
    void launcher.run().then(gone, (error: Error) => {
      process.stderr.write(`acdev: ${ask.id}: ${error.message}\n`)
      gone()
    })
    return {
      close: () => void launcher.close(true).finally(gone),
      visible: (on) => link.push({ type: 'visibility', visible: on }),
    }
  }

  #nativesFor(peer: Peer): boolean {
    return peer.kind === 'desktop' || this.#recordOf(peer)?.app?.package.system === true
  }

  #recordOf(peer: Peer): Running | null {
    if (this.#desktop?.peer.id === peer.id) return this.#desktop
    return this.#running.find((r) => r.peer.id === peer.id) ?? null
  }

  #answer(peer: Peer, service: string, method: string, args: readonly unknown[]): unknown {
    const desktop = peer.kind === 'desktop'
    const me = this.#recordOf(peer)
    switch (`${service}.${method}`) {
      case 'page.shown':
        if (desktop) this.#desktopOnScreen()
        return null
      case 'window.ready':
      case 'window.requestAttention':
        return null
      case 'window.setTitle': {
        if (!me || desktop) return null
        me.title = String(args[0] ?? '') || me.app!.app.label
        this.#toDesktop({ type: 'windowtitle', window: me.window, appId: me.app!.app.id, title: me.title })
        return null
      }
      case 'window.setMenus': {
        if (!me || desktop) return null
        me.menus = Array.isArray(args[0]) ? args[0] : []
        this.#toDesktop({ type: 'windowmenus', window: me.window, app: me.app!.app.id, instance: me.peer.instance, menus: me.menus })
        return null
      }
      case 'window.openUrl':
        return this.#openLink(String(args[0] ?? ''), null, false, this.#nativesFor(peer))
      case 'page.notify': {
        const options = (args[0] ?? {}) as Record<string, unknown>
        const clip = (value: unknown, max: number) => (typeof value === 'string' ? value.slice(0, max) : '')
        this.#toDesktop({
          type: 'notification', window: 0, app: me?.app?.app.id ?? null, label: me?.app?.app.label ?? null,
          title: clip(options['title'], 200), body: clip(options['body'], 2000), icon: clip(options['icon'], 4096), tag: clip(options['tag'], 200),
        })
        return true
      }
      case 'actions.event':
        if (me && !desktop) this.#operations.event(me.link, args[0])
        return null
      case 'apps.list':
        return this.#registry.listed()
      case 'apps.open':
        return this.#open(peer, args)
      case 'apps.handlers':
        return this.#handlers(String(args[0] ?? ''))
      case 'apps.openPath': {
        const options = (args[1] ?? {}) as { app?: unknown }
        return this.#openFile(String(args[0] ?? ''), typeof options.app === 'string' ? options.app : null, false, this.#nativesFor(peer), peer)
      }
      case 'apps.setDefault':
        return this.#setDefault(args)
      case 'apps.unlend':
        return this.#unlend(args[0])
      case 'capabilities.request': {
        const name = String(args[0] ?? '')
        const declared = desktop || Object.hasOwn(me?.app?.app.capabilities ?? {}, name)
        return { name, kind: 'service', state: declared ? 'available' : 'not-declared', reason: declared ? '' : `not in the capabilities of ${me?.app?.app.label ?? 'this app'}`, optional: false }
      }
      case 'permissions.list':
        return []
      case 'permissions.pending':
        return []
      case 'windows.screenshot':
        return this.#screenshot(args[0])
      case 'windows.invokeMenu':
        return this.#invokeMenu(args)
      case 'desktops.list':
        return { desktops: [{ id: this.#registry.desktop.desktop.id, name: this.#registry.desktop.desktop.name }], current: this.#registry.desktop.desktop.id }
      case 'session.others':
        return []
      case 'session.logout':
        setTimeout(() => this.end(0), 0)
        return null
    }
    throw unsupported(service, method)
  }

  async #screenshot(given: unknown): Promise<unknown> {
    const { screen, window, path } = (given ?? {}) as { screen?: unknown; window?: unknown; path?: unknown }
    if (window !== undefined && window !== null) throw unsupported('windows', 'screenshot of one window')
    if (screen !== undefined && screen !== null && screen !== 0) throw unsupported('windows', `screenshot of screen ${String(screen)}`)
    if (typeof path !== 'string' || !path.startsWith('/')) throw badRequest('windows.screenshot: path is an absolute path')
    const { width, height } = await this.host.shell.screenshot(path)
    return { path, width, height }
  }

  #invokeMenu(args: readonly unknown[]): null {
    const target = (args[0] ?? {}) as { window?: unknown; pid?: unknown }
    const window = typeof target === 'number' ? target : target.window
    const owner = this.#apps().find((r) => r.window === window || r.view.windows.has(Number(window)))
    if (!owner) throw notFound('windows.invokeMenu: no app owns that window')
    owner.link.push({ type: 'menuinvoke', menu: args[1] ?? null, item: args[2] ?? null })
    return null
  }

  #open(peer: Peer, args: readonly unknown[]): unknown {
    const desktop = peer.kind === 'desktop'
    const [target, rawRequest] = typeof args[0] === 'string' ? [args[0], args[1]] : [null, args[0]]
    const request = rawRequest && typeof rawRequest === 'object' ? { ...(rawRequest as Record<string, unknown>) } : null
    const options = (typeof args[0] === 'string' ? args[2] : args[1]) as Record<string, unknown> | undefined
    const newWindow = options?.['newWindow'] === true
    const root = options?.['root'] === undefined || options['root'] === null ? null : LocalSession.#folder(options['root'])
    if (root && !desktop) throw forbidden('only the desktop lends an app a folder (options.root)')
    const kind = request?.['kind']
    const system = kind === 'open-link' || kind === 'open-file'
    if (root === null && (target === null || system)) {
      if (!request) throw badRequest('apps.open needs an app id or a system request')
      if (kind === 'open-link') return this.#openLink(String(request['url'] ?? ''), target, newWindow, this.#nativesFor(peer))
      if (kind === 'open-file') {
        const path = request['path'] ?? request['file']
        if (typeof path !== 'string' || !path) throw badRequest('an open-file request needs a path here')
        return this.#openFile(path, target, newWindow, false, peer)
      }
      throw badRequest('a system request is open-file or open-link')
    }
    if (target === null) throw badRequest('lending a folder names the app: apps.open(app, request, {root})')
    const app = this.#registry.app(target)
    if (!app) throw notFound(`no app ${target}`)
    if (root && !declares(app, 'fs')) throw refusal(409, 'not_accepted', `${target} does not declare "fs" in its capabilities: it cannot take a folder`)
    if (request && !system) {
      if (typeof kind !== 'string') throw refusal(400, 'untyped_request', `a request to ${target} needs a kind`)
      if (!app.app.requests.includes(kind)) throw refusal(409, 'not_accepted', `${target} does not accept ${kind} requests (its manifest's requests)`)
    }
    const path = LocalSession.#path(peer, app, options?.['path'])
    return this.#start(app, request, newWindow, root?.dir ?? null, { ...this.#placing(peer, options, target), ...(path !== null && { path }) })
  }

  #placing(peer: Peer, options: Record<string, unknown> | undefined, target: string): Placing {
    const size = options?.['size']
    const sized =
      Array.isArray(size) && size.length === 2 && size.every((n) => Number.isInteger(n) && n > 0) ? ([size[0], size[1]] as const) : null
    if (size !== undefined && sized === null) throw badRequest('options.size is [width, height] in whole logical pixels')
    const hidden = options?.['hidden']
    if (hidden !== undefined && typeof hidden !== 'boolean') throw badRequest('options.hidden is true or false')
    if (hidden === true && peer.kind !== 'desktop' && peer.app !== target) throw forbidden('only the desktop or the app itself opens a window hidden')
    const shown = hidden === undefined ? {} : { hidden }
    const parent = options?.['parent']
    if (parent === undefined || parent === null) return { size: sized, parent: null, modal: false, ...shown }
    if (typeof parent !== 'number' || !Number.isInteger(parent)) throw badRequest('options.parent is a window number')
    const owner = this.#all().find((r) => r.window === parent)
    if (!owner) throw notFound(`no window ${parent}`)
    if (peer.kind !== 'desktop' && owner.app?.app.id !== peer.app) throw forbidden(`window ${parent} is not one of ${peer.app ?? 'this caller'}'s`)
    return { size: sized, parent, modal: options?.['modal'] === true, ...shown }
  }

  /** `options.path`: an app opens a new window of its own at one of its pages instead of its entry (`/…` of its origin) */
  static #path(peer: Peer, app: LocalApp, given: unknown): string | null {
    if (given === undefined || given === null) return null
    if (peer.kind !== 'app' || peer.app !== app.app.id) throw forbidden('only an app opens a window of its own at a page (options.path)')
    if (!PageSource.isHtml(app.app.entry)) throw badRequest(`options.path: ${app.app.id}'s entry is not an HTML page`)
    if (PageSource.ownPage(given) === null) throw badRequest("options.path is a page of the app's own origin: /…, no fragment")
    return given as string
  }

  static #folder(given: unknown): { dir: string } {
    const root = given as { dir?: unknown } | string
    const dir = typeof root === 'string' ? root : root?.dir
    if (typeof dir !== 'string' || !dir.startsWith('/')) throw badRequest('options.root is a folder: an absolute path, or {dir, label}')
    return { dir }
  }

  #lendFolder(record: Running, dir: string): string {
    const [entry] = sys().lendPaths?.(record.app!.app.id, [dir]) ?? []
    if (!entry || entry.kind !== 'directory') throw badRequest(`${dir} is not a folder this session can lend`)
    let folders = this.#lentFolders.get(record.peer.id)
    if (!folders) this.#lentFolders.set(record.peer.id, (folders = new Map()))
    folders.set(dir, entry.name)
    return entry.name
  }

  #unlend(given: unknown): unknown {
    if (typeof given !== 'string' || !given) throw badRequest("apps.unlend needs a folder's path")
    let revoked = 0
    for (const record of this.#apps()) {
      const name = this.#lentFolders.get(record.peer.id)?.get(given)
      if (name === undefined) continue
      this.#lentFolders.get(record.peer.id)!.delete(given)
      record.link.push({ type: 'unlend', name })
      revoked++
    }
    return { revoked }
  }

  #opener(): LocalOpener {
    if (!this.host.opener) throw unsupported('apps', 'openPath')
    return this.host.opener
  }

  #chosen(mime: string, natives: ReturnType<LocalOpener['natives']>): Chosen | null {
    return this.#opener().chosen(mime, natives, (id) => this.#registry.app(id) !== undefined, (type) => this.#registry.forType(type)?.app.id ?? null)
  }

  #reachable(peer: Peer, path: string): boolean {
    const real = (at: string) => {
      try {
        return sys().realpath(at)
      } catch {
        return null
      }
    }
    const file = real(path)
    if (file === null) return false
    const inside = (dir: string) => {
      const root = real(dir)
      return root !== null && (file === root || file.startsWith(root.endsWith('/') ? root : `${root}/`))
    }
    const places = (this.host.settings ?? settings()).places
    if (places && inside(places)) return true
    return [...(this.#lentFolders.get(peer.id)?.keys() ?? [])].some(inside)
  }

  async #openFile(path: string, target: string | null, newWindow: boolean, nativesAllowed: boolean, caller: Peer | null): Promise<unknown> {
    if (!path.startsWith('/')) throw badRequest(`${path} is not an absolute path`)
    if (caller !== null && !this.#reachable(caller, path)) {
      throw forbidden(`${path} is outside what this session gives pages on the host (the session's places folder and folders lent to the caller)`)
    }
    const opener = this.#opener()
    const mime = opener.mimeOf(path)
    let chosen: Chosen | null
    if (target !== null && this.#registry.app(target)) chosen = { kind: 'acde', app: target }
    else if (target !== null && target.endsWith(DESKTOP_SUFFIX)) {
      if (!nativesAllowed) throw forbidden(`${target}: only the desktop and system apps open files with programs`)
      const native = opener.natives(mime).find((n) => n.id === target)
      if (!native) throw notFound(`${target} does not open ${mime}`)
      chosen = { kind: 'native', native }
    } else if (target !== null) throw notFound(`no app ${target}`)
    else chosen = this.#chosen(mime, opener.natives(mime))
    if (chosen?.kind === 'acde') {
      const app = this.#registry.app(chosen.app)!
      const [entry] = sys().lendPaths?.(app.app.id, [path]) ?? []
      if (!entry) throw badRequest(`${path} is neither a file nor a folder this session can lend`)
      return this.#start(app, { kind: 'open-file', file: entry.label, entry }, newWindow)
    }
    if (chosen?.kind === 'native') {
      if (!nativesAllowed) throw refusal(404, 'no_app', `no app opens ${mime} (${path})`)
      return this.#launchNative(chosen.native, path, 'openPath with a program')
    }
    if (nativesAllowed && this.host.openDefault) {
      await this.host.openDefault(path)
      return { kind: 'native', id: null, window: 0, pid: 0 }
    }
    throw refusal(404, 'no_app', `no app opens ${mime} (${path})`)
  }

  #handlers(path: string): unknown {
    const opener = this.#opener()
    const mime = opener.mimeOf(path)
    const natives = opener.natives(mime)
    const chosen = this.#chosen(mime, natives)
    const preferred = chosen?.kind === 'acde' ? chosen.app : chosen?.kind === 'native' ? chosen.native.id : null
    const handles = (types: readonly string[]) => types.some((t) => t === mime || (t.endsWith('/*') && mime.split('/')[0] === t.slice(0, -2)))
    const acde = this.#registry.apps.filter((a) => handles(a.app.mimeTypes)).map((a) => ({
      kind: 'acde', id: a.app.id, label: a.app.label, icon: a.app.icon, default: preferred === a.app.id, system: a.package.system,
    }))
    const native = natives.map((n) => ({ kind: 'native', id: n.id, label: n.label, icon: n.icon ?? '', default: preferred === n.id }))
    return { mime: mime === UNKNOWN ? '' : mime, association: mime === UNKNOWN ? null : mime, handlers: [...acde, ...native] }
  }

  #setDefault(args: readonly unknown[]): unknown {
    const opener = this.#opener()
    const mime = args[0]
    if (typeof mime !== 'string' || !mime.includes('/')) throw badRequest('setDefault needs a MIME type')
    const handler = args[1]
    if (typeof handler !== 'string') throw badRequest('setDefault needs an app id or a .desktop id')
    const id = this.#registry.app(handler) ? LocalOpener.desktopId(handler) : opener.natives(mime).some((n) => n.id === handler) ? handler : null
    if (id === null) throw notFound(`${handler} is neither an app nor a program that opens ${mime}`)
    try {
      opener.remember(mime, id)
    } catch (error) {
      throw refusal(503, 'unavailable', (error as Error).message)
    }
    return handler
  }

  async #openLink(url: string, target: string | null, newWindow: boolean, nativesAllowed: boolean): Promise<unknown> {
    const colon = url.indexOf(':')
    if (colon <= 0) throw badRequest(`${url} is not a URL`)
    const scheme = url.slice(0, colon).toLowerCase()
    const request = { kind: 'open-link', url }
    if (target !== null) {
      const app = this.#registry.app(target)
      if (!app) throw notFound(`no app ${target}`)
      return this.#start(app, request, newWindow)
    }
    const app = this.#registry.forScheme(scheme)
    if (app) return this.#start(app, request, newWindow)
    const mime = `${SCHEME_HANDLER}${scheme}`
    const chosen = this.host.opener ? this.#chosen(mime, this.host.opener.natives(mime)) : null
    if (chosen?.kind === 'acde') return this.#start(this.#registry.app(chosen.app)!, request, newWindow)
    if (chosen?.kind === 'native' && nativesAllowed) return this.#launchNative(chosen.native, url, 'open-link with a program')
    if (WEB_SCHEMES.has(scheme) && this.host.openDefault) {
      await this.host.openDefault(LocalSession.#href(url))
      return { kind: 'native', id: null, window: 0, pid: 0 }
    }
    throw refusal(404, 'no_app', `no app opens ${scheme}: links (${url})`)
  }

  static #href(url: string): string {
    try {
      return new globalThis.URL(url).href
    } catch {
      throw badRequest(`${url} is not a URL`)
    }
  }

  #launchNative(native: Native, target: string, what: string): unknown {
    const spawn = sys().spawn
    if (!spawn) throw unsupported('apps', what)
    const pid = spawn(['gio', 'launch', native.file, target], { env: { ...process.env } as Record<string, string>, prefix: `[${native.id}] ` }, () => {})
    return { kind: 'native', id: native.id, window: 0, pid }
  }

  #start(
    app: LocalApp, request: Record<string, unknown> | null, newWindow: boolean, folder: string | null = null,
    placing: Placing = { size: null, parent: null, modal: false },
  ): unknown {
    const id = app.app.id
    const fresh = newWindow && app.app.multiple
    const running = fresh ? undefined : this.#apps().filter((r) => r.app!.app.id === id).sort((a, b) => a.peer.instance - b.peer.instance)[0]
    if (running) {
      const root = folder === null ? null : this.#lendFolder(running, folder)
      if (root !== null) running.link.push({ type: 'lend', name: root })
      if (request) running.link.push({ type: 'request', request: root === null ? request : { ...request, root }, lent: [] })
      this.host.shell.focus(running.window)
      return { kind: 'acde', id, app: id, window: running.window, pid: process.pid, instance: running.peer.instance, running: true }
    }
    const instance = (this.#instances.get(id) ?? 0) + 1
    this.#instances.set(id, instance)
    const peer = this.#peer('app', id, null, instance)
    const lent = folder === null ? null : sys().lendPaths?.(id, [folder])?.[0] ?? null
    if (folder !== null && (!lent || lent.kind !== 'directory')) throw badRequest(`${folder} is not a folder this session can lend`)
    const given = this.#grants.appWelcome(app, instance, request && lent ? { ...request, root: lent.name } : request)
    const welcome = placing.path === undefined ? given : { ...given, path: placing.path }
    const link = new LocalLink(welcome, peer, this)
    const view = this.hub.view()
    const sized: GrantOptions = {
      mode: 'free',
      ...windowGrant(welcome, placing.size ?? app.app.size),
      ...(placing.parent !== null && { parent: placing.parent, modal: placing.modal }),
      ...((placing.hidden ?? app.app.window.hidden) === true && { hidden: true }),
    }
    let record: Running | null = null
    const grant = (): GrantOptions => {
      this.hub.flush()
      const place = record && record.window !== 0 ? this.#places.get(record.window) : undefined
      return place && placing.parent === null ? { ...sized, rect: [...place] } : sized
    }
    const seat: Seat = {
      shell: view.shell, devtools: this.#devtools.for(peer.id), grant, windows: this.windows, appearance: this.#appearance.portalFor(peer.id),
      backend: this.#backendHost(id),
      fresh: () => {
        const now = this.host.rescan().app(id)
        if (!now) return null
        const again = this.#grants.appWelcome(now, instance, null)
        return { found: { dir: now.dir, app: now.app, resources: now.resources }, grants: again.grants, tier: again.tier }
      },
    }
    const launcher = this.host.launcher(sessionOf(welcome, 'app'), link, seat)
    const web = `${id}#${instance}`
    record = { peer, link, view, launcher, app, window: 0, title: app.app.label, menus: null, web }
    this.#running.push(record)
    try {
      launcher.start()
    } catch (error) {
      this.#gone(record)
      throw refusal(503, 'unavailable', `${id}: ${(error as Error).message}`)
    }
    record.window = [...view.windows][0] ?? 0
    if (lent) {
      this.#lentFolders.set(peer.id, new Map([[folder!, lent.name]]))
      link.push({ type: 'lend', name: lent.name })
    }
    this.#toDesktop({ type: 'windowopen', window: record.window, appId: id, title: app.app.label, web, instance })
    void launcher.run().then(
      () => this.#gone(record),
      (error: Error) => {
        process.stderr.write(`acdev: ${web}: ${error.message}\n`)
        this.#gone(record)
      },
    )
    return { kind: 'acde', id, app: id, window: record.window, pid: process.pid, instance }
  }

  #backendHost(id: string): BackendHost {
    const known = this.#backendHosts.get(id)
    if (known) return known
    const peer = this.#peer('app', id, null, 0)
    const host = new BackendCallsHost({
      app: () => this.#registry.app(id)?.app,
      choose: hostChoose,
      messageBox: hostMessageBox,
      open: ({ request, options }) => this.call(peer, 'apps', 'open', [id, request, { ...options, newWindow: true }]),
      started: () => this.#appRunning(id, true),
      ended: () => this.#appEnded(id),
    })
    this.#backendHosts.set(id, host)
    return host
  }

  #appRunning(id: string, running: boolean): void {
    if (running === this.#runningApps.has(id)) return
    if (running) this.#runningApps.add(id)
    else this.#runningApps.delete(id)
    if (!this.#ending) this.#toDesktop({ type: 'apprunning', app: id, running })
  }

  #appEnded(id: string): void {
    this.#appRunning(id, false)
    for (const record of this.#apps().filter((r) => r.app!.app.id === id)) void record.launcher.close(true)
  }

  #gone(record: Running): void {
    const at = this.#running.indexOf(record)
    if (at < 0) return
    this.#running.splice(at, 1)
    this.#services.forget(record.peer)
    this.#operations.gone(record.link)
    this.#appearance.forget(record.peer.id)
    record.link.close()
    record.view.releaseAll()
    this.#refs.delete(record.window)
    this.#places.delete(record.window)
    this.#lentFolders.delete(record.peer.id)
    this.#devtools.forget(record.peer.id)
    if (record.window && !this.#ending) this.#toDesktop({ type: 'windowclose', window: record.window })
  }

  frame(peer: Peer, frame: Record<string, unknown>): void {
    if (peer.kind === 'service') return this.#services.frame(peer, frame)
    const release = (frame['release'] as { fn?: unknown } | undefined)?.fn
    if (typeof release === 'number') this.#services.release(peer, release)
  }
}
