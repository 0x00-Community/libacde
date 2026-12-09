import type {
  AppFrame, AppMenu, AppMenuItem, BackdropEffect, CurrentMaterial, MaterialName, MaterialOptions, NativeWindow, WindowApp, WindowEdge, WindowEventName, WindowMaterial, WindowMode,
  WallTone, WindowBounds, WindowControlsOptions, WindowOutput, WindowRect, WindowSizeLimits, WindowState,
} from '@acde/api'
import type { AppOrigin, ServiceShape, WebInit, WireMenu } from './contract'
import { Level, Log } from './log'
import { WINDOWS_EVENT_NAMES, windowsEventName, type Modifiers, type NativeSurface, type WindowEvent } from './native'
import { chordMatches } from './keys'
import { Notices } from './notices'
import { Rpc } from './rpc'
import { CapabilityCheck, type CapabilitySnapshot } from './broker/access/capabilities'
import { Permits } from './broker/access/approval/permits'
import type { Approval } from './broker/access/approval/permissions'
import type { HandOver } from './pagecalls'
import { cornerShape } from './frametheme.ts'
import { CAPABILITY_MODULES, type CapabilityStatus } from '@acde/api/manifest'
import type { WindowFrames } from './windowframe'

export class WindowList {
  static readonly EVENTS = WINDOWS_EVENT_NAMES
  static readonly STATES: readonly WindowState[] = ['normal', 'minimized', 'filled', 'fullscreen']
  readonly notices = new Notices()
  readonly #windows = new Map<number, NativeWindow>()
  readonly #rpc: Rpc

  constructor(rpc: Rpc, rows: readonly NativeWindow[] = []) {
    this.#rpc = rpc
    for (const row of rows) this.#windows.set(row.id, { ...row })
  }

  deliver(event: WindowEvent): void {
    if (event.type === 'window') {
      this.#snapshot(event)
      return
    }
    this.#track(event)
    this.notices.emit(`windows:${windowsEventName(event.type)}`, event)
  }

  #snapshot(event: WindowEvent): void {
    const rect = WindowList.#bounds(event['rect'])
    const state = WindowList.STATES.find((known) => known === event['state']) ?? 'normal'
    const text = (value: unknown) => (typeof value === 'string' && value ? value : null)
    const number = (value: unknown) => (typeof value === 'number' ? value : undefined)
    const was = this.#windows.get(event.window)
    const web = event['web'] === true || was?.web === true
    const instance = number(event['instance'])
    const desk = number(event['desk'])
    const key = text(event['key']) ?? was?.key ?? null
    const stage = event['stage'] === true
    const unresponsive = event['unresponsive'] === true
    const topmost = event['topmost'] === true
    const placed = {
      ...(rect ? { rect } : {}), ...(instance !== undefined ? { instance } : {}), ...(desk !== undefined ? { desk } : {}), ...(key ? { key } : {}),
      ...(stage ? { stage } : {}), ...(unresponsive ? { unresponsive } : {}), ...(topmost ? { topmost } : {}),
    }
    this.#windows.set(event.window, { id: event.window, appId: text(event['appId']), title: text(event['title']), ...(web ? { web } : {}), state, ...placed })
    this.notices.emit('windows:window', event)
    for (const old of WindowList.older(event)) this.notices.emit(`windows:${windowsEventName(old.type)}`, old)
  }

  static older(event: WindowEvent): WindowEvent[] {
    const window = event.window
    const of = (type: WindowEvent['type'], fields: Record<string, unknown> = {}): WindowEvent => ({ type, window, ...fields })
    const naming = { appId: event['appId'] ?? null, title: event['title'] ?? null }
    if (event['first'] === true) return WindowList.#opened(event, of, naming)
    const changed = new Set(Array.isArray(event['changed']) ? event['changed'] as string[] : [])
    const out: WindowEvent[] = []
    if (changed.has('appId') || changed.has('title')) out.push(of('windowtitle', naming))
    if (changed.has('state')) out.push(of('windowstate', { state: event['state'], previous: event['previous'] ?? 'normal' }))
    if (changed.has('active') && event['active'] === true) out.push(of('windowactivate'))
    if (changed.has('parent')) out.push(of('windowparent', { parent: event['parent'] }))
    if (changed.has('desk')) out.push(of('windowdesk', { desk: event['desk'] }))
    if (changed.has('rect')) out.push(of('windowgeometry', { rect: event['rect'] }))
    if (changed.has('unresponsive')) out.push(of(event['unresponsive'] === true ? 'windowhang' : 'windowresponsive'))
    return out
  }

  static #opened(event: WindowEvent, of: (type: WindowEvent['type'], fields?: Record<string, unknown>) => WindowEvent, naming: object): WindowEvent[] {
    const web = event['web'] === true ? { web: true } : {}
    const icon = typeof event['icon'] === 'string' ? { icon: event['icon'] } : {}
    const key = typeof event['key'] === 'string' && event['key'] ? { key: event['key'] } : {}
    const out = [of('windowopen', { ...naming, instance: event['instance'], desk: event['desk'], ...web, ...icon, ...key })]
    if (event['state'] !== undefined && event['state'] !== 'normal') out.push(of('windowstate', { state: event['state'], previous: 'normal' }))
    if (event['active'] === true) out.push(of('windowactivate'))
    if (typeof event['parent'] === 'number') out.push(of('windowparent', { parent: event['parent'] }))
    if (event['rect'] !== undefined) out.push(of('windowgeometry', { rect: event['rect'] }))
    return out
  }

  #track(event: WindowEvent): void {
    if (event.type === 'windowclose' || event.type === 'windowcrash') return void this.#windows.delete(event.window)
    const was = this.#windows.get(event.window)
    if (event.type === 'windowstate') {
      const state = WindowList.STATES.find((known) => known === event['state'])
      if (was && state) this.#windows.set(event.window, { ...was, state })
      return
    }
    if (event.type === 'currentdesk') return
    if (event.type === 'windowdesk') {
      if (was && typeof event['desk'] === 'number') this.#windows.set(event.window, { ...was, desk: event['desk'] })
      return
    }
    if (event.type === 'windowgeometry') {
      const rect = WindowList.#bounds(event['rect'])
      if (was && rect) this.#windows.set(event.window, { ...was, rect })
      return
    }
    if (event.type !== 'windowopen' && event.type !== 'windowtitle') return
    const text = (value: unknown, fallback: string | null) => (typeof value === 'string' && value ? value : fallback)
    const web = event['web'] === true || was?.web === true
    const appId = text(event['appId'], was?.appId ?? null)
    const title = text(event['title'], was?.title ?? null)
    const rect = WindowList.#bounds(event['rect']) ?? was?.rect
    const instance = typeof event['instance'] === 'number' ? event['instance'] : was?.instance
    const desk = typeof event['desk'] === 'number' ? event['desk'] : was?.desk
    const key = text(event['key'], was?.key ?? null)
    const placed = {
      ...(rect ? { rect } : {}), ...(instance !== undefined ? { instance } : {}), ...(desk !== undefined ? { desk } : {}), ...(key ? { key } : {}),
    }
    this.#windows.set(event.window, { id: event.window, appId, title, ...(web ? { web } : {}), state: was?.state ?? 'normal', ...placed })
  }

  static #bounds(value: unknown): WindowRect | undefined {
    const rect = value as Partial<Record<keyof WindowRect, unknown>> | null
    const numbers = rect && [rect.x, rect.y, rect.width, rect.height].every((n) => typeof n === 'number' && Number.isFinite(n))
    return numbers ? { x: rect.x as number, y: rect.y as number, width: rect.width as number, height: rect.height as number } : undefined
  }

  screenshot(path: string): Promise<{ width: number; height: number }> {
    return this.#call('screenshot', path) as Promise<{ width: number; height: number }>
  }

  #call(method: 'launch' | 'close' | 'screenshot', ...args: unknown[]): Promise<unknown> {
    const call = this.#rpc.call('windows', method, args)
    call.catch((error: Error) => Log.write(Level.Warn, 'acde_host', `windows.${method}: ${error.message}`))
    return call
  }

  readonly api = {
    on: this.notices.for('windows', WindowList.EVENTS),
    list: (): NativeWindow[] => [...this.#windows.values()].map((window) => ({ ...window })),
    launch: (argv: string[], options?: { cwd?: string; env?: Record<string, string>; slot?: boolean }): Promise<number> =>
      this.#call('launch', argv, options ?? {}) as Promise<number>,
    close: (id: number): void => void this.#call('close', id),
  }
}

type OwnEvent = WindowEventName | 'accent' | 'wallTone'

type PageLike = { dispatchEvent(event: Event): boolean; Event: typeof Event; document: Document }

type GrabHint = readonly [x: number, y: number, width: number, height: number, edges: number]

class GrabHints {
  static readonly #MOST = 256
  #script: GrabHint[] = []
  #regions: GrabHint[] = []
  #queued = false
  readonly #send: (hint: GrabHint) => void

  constructor(send: (hint: GrabHint) => void) {
    this.#send = send
  }

  script(hint: GrabHint): void {
    if (hint[2] <= 0 || hint[3] <= 0) this.#script = []
    else if (this.#script.length < GrabHints.#MOST) this.#script.push(hint)
    this.#queue()
  }

  regions(rects: Float64Array): void {
    this.#regions = []
    for (let i = 0; i + 3 < rects.length; i += 4) {
      const [x, y] = [Math.floor(rects[i]!), Math.floor(rects[i + 1]!)]
      this.#regions.push([x, y, Math.ceil(rects[i]! + rects[i + 2]!) - x, Math.ceil(rects[i + 1]! + rects[i + 3]!) - y, 0])
    }
    this.#queue()
  }

  #queue(): void {
    if (this.#queued) return
    this.#queued = true
    globalThis.queueMicrotask(() => {
      this.#queued = false
      this.#send([0, 0, 0, 0, 0])
      for (const hint of [...this.#regions, ...this.#script]) this.#send(hint)
    })
  }
}

export class WindowSelf {
  static readonly #EDGES: Record<WindowEdge, number> = { top: 1, bottom: 2, left: 4, right: 8 }
  static readonly #OWN: Record<OwnEvent, true> = {
    activate: true,
    deactivate: true,
    beforeclose: true,
    request: true,
    suspend: true,
    resume: true,
    grab: true,
    grablost: true,
    state: true,
    output: true,
    hostcontrols: true,
    minimizable: true,
    accent: true,
    wallTone: true,
    bounds: true,
  }
  static readonly EVENTS: readonly string[] = [...Object.keys(WindowSelf.#OWN), 'shortcut']
  readonly #rpc: Rpc
  readonly #surface: NativeSurface
  readonly #page: PageLike
  readonly #hints = new GrabHints((hint) => this.#surface.setGrabHint(...hint))
  #menus: AppMenu[] = []
  readonly #handlers = new Map<OwnEvent, Set<(value?: unknown) => unknown>>()
  #unmount: (() => void) | null = null
  readonly #opening: Record<string, unknown>[]
  #handing: boolean
  #state: WindowState = 'normal'
  #bounds: WindowBounds = Object.freeze({ x: 0, y: 0, width: 0, height: 0 })
  #visible = true
  #hostControls: boolean | null = null
  #output: WindowOutput
  #accent: string | null = null
  #wallTone: WallTone = null
  #material: CurrentMaterial = Object.freeze({ material: 'none', options: Object.freeze({}) })
  onVisible: (visible: boolean) => void = () => {}
  onTitle: (title: string) => void = () => {}
  onZoom: (factor: number) => number = () => {
    throw new TypeError('acde.window.setZoom: this window has no page zoom')
  }
  zoomOf: () => number = () => 1
  onServeScheme: (name: string, standard: boolean) => void = () => {
    throw new TypeError('acde.window.serveScheme: this page serves no schemes')
  }
  onLoad: (url: string | null, history: 'push' | 'replace') => void = () => {
    throw new TypeError('acde.window.load: this page cannot navigate')
  }
  handOver: HandOver | null = null

  readonly #addAlias: (from: string, path: string) => void
  readonly #frames: WindowFrames | null

  constructor(
    rpc: Rpc,
    surface: NativeSurface,
    page: PageLike,
    opening: Record<string, unknown> | null,
    output: WindowOutput,
    addAlias: (from: string, path: string) => void = () => {
      throw new TypeError('acde.window.alias: this page loads no aliased URLs')
    },
    frames: WindowFrames | null = null,
  ) {
    this.#frames = frames
    this.#rpc = rpc
    this.#surface = surface
    this.#page = page
    this.#opening = opening ? [opening] : []
    this.#handing = opening !== null
    this.#output = output
    this.#addAlias = addAlias
  }

  #serveScheme(name: unknown, options: { standard?: unknown } | null | undefined): void {
    if (typeof name !== 'string' || !/^[a-z][a-z0-9+.-]*$/i.test(name)) throw new TypeError('acde.window.serveScheme: name is a URL scheme, without the colon')
    this.onServeScheme(name, options?.standard === true)
  }

  #load(url: unknown, options: { history?: unknown } | null | undefined): void {
    if (typeof url !== 'string') throw new TypeError('acde.window.load: url is a string')
    const history = options?.history ?? 'push'
    if (history !== 'push' && history !== 'replace') throw new TypeError("acde.window.load: history is 'push' or 'replace'")
    this.onLoad(url, history)
  }

  #alias(from: unknown, path: unknown): void {
    if (typeof from !== 'string' || !/^[a-z][a-z0-9+.-]*:\/\//i.test(from)) throw new TypeError('acde.window.alias: from is a URL prefix <scheme>://…')
    if (typeof path !== 'string' || !path.startsWith('/') || path.startsWith('//')) throw new TypeError('acde.window.alias: to is a path of the page\'s origin, /…')
    this.#addAlias(from, path)
  }

  get state(): WindowState {
    return this.#state
  }

  get frame(): AppFrame {
    return this.#frames?.frame ?? true
  }

  #setFrame(frame: AppFrame, controls?: WindowControlsOptions): void {
    if (!this.#frames) throw Object.assign(new Error('acde.window.setFrame: this window has no frame to change'), { name: 'NotSupportedError' })
    this.#frames.set(frame, controls)
  }

  get output(): WindowOutput {
    return this.#output
  }

  get minimizable(): boolean {
    return this.#surface.minimizable !== false
  }

  get hostControls(): boolean {
    return this.#hostControls ?? this.#surface.hostControls === true
  }

  hostControlsChanged(on: boolean): void {
    if (on === this.hostControls) return
    this.#hostControls = on
    this.emit('hostcontrols', on)
  }

  dragRegions(rects: Float64Array): void {
    this.#hints.regions(rects)
  }

  changed(state: string, previous: string): void {
    this.#state = state as WindowState
    this.emit('state', { state, previous })
  }

  get bounds(): WindowBounds {
    return this.#bounds
  }

  get visible(): boolean {
    return this.#visible
  }

  placed(bounds: WindowBounds, visible = this.#visible): void {
    this.#visible = visible
    const next = Object.freeze({ x: bounds.x, y: bounds.y, width: bounds.width, height: bounds.height })
    if (JSON.stringify(next) === JSON.stringify(this.#bounds)) return
    this.#bounds = next
    this.emit('bounds', next)
  }

  #setBounds(given: Partial<WindowBounds>): void {
    if (!given || typeof given !== 'object') throw new TypeError('acde.window.setBounds: bounds is {x?, y?, width?, height?}')
    const number = (key: keyof WindowBounds) => {
      const value = given[key]
      if (value === undefined) return NaN
      if (typeof value !== 'number' || !Number.isFinite(value)) throw new TypeError(`acde.window.setBounds: ${key} is a finite number`)
      if ((key === 'width' || key === 'height') && value < 1) throw new TypeError(`acde.window.setBounds: ${key} is at least 1`)
      return Math.round(value)
    }
    this.#geometry('setBounds').setBounds!(number('x'), number('y'), number('width'), number('height'))
  }

  #setSizeLimits(given: WindowSizeLimits): void {
    if (!given || typeof given !== 'object') throw new TypeError('acde.window.setSizeLimits: limits is {minWidth?, minHeight?, maxWidth?, maxHeight?}')
    const number = (key: keyof WindowSizeLimits) => {
      const value = given[key]
      if (value === undefined || value === null || value === 0) return 0
      if (typeof value !== 'number' || !Number.isFinite(value) || value < 0) throw new TypeError(`acde.window.setSizeLimits: ${key} is 0 (none) or a positive number`)
      return Math.round(value)
    }
    const limits = [number('minWidth'), number('minHeight'), number('maxWidth'), number('maxHeight')] as const
    if ((limits[2] && limits[0] > limits[2]) || (limits[3] && limits[1] > limits[3])) throw new RangeError('acde.window.setSizeLimits: a minimum is above its maximum')
    this.#geometry('setSizeLimits').setSizeLimits!(...limits)
  }

  #show(visible: boolean): void {
    this.#geometry(visible ? 'show' : 'hide').setVisible!(visible)
    this.#visible = visible
  }

  #geometry(method: string): NativeSurface {
    const surface = this.#surface
    const needs: Record<string, keyof NativeSurface> = { setBounds: 'setBounds', setSizeLimits: 'setSizeLimits', center: 'center', show: 'setVisible', hide: 'setVisible' }
    if (typeof surface[needs[method]!] !== 'function') {
      throw Object.assign(new Error(`acde.window.${method}: this window system cannot do it (see acde:capabilities window)`), { name: 'NotSupportedError' })
    }
    return surface
  }

  moved(output: WindowOutput): void {
    const was = this.#output
    this.#output = output
    if (JSON.stringify(was) !== JSON.stringify(output)) this.emit('output', output)
  }

  tint(accent: string | null): void {
    if (accent === this.#accent) return
    this.#accent = accent
    this.emit('accent', accent)
  }

  shade(tone: WallTone): void {
    if (tone === this.#wallTone) return
    this.#wallTone = tone
    this.emit('wallTone', tone)
  }

  static output(width: number, height: number, scale: number, workArea?: WindowRect | null): WindowOutput {
    return Object.freeze({ width, height, scale, workArea: Object.freeze({ ...(workArea ?? { x: 0, y: 0, width, height }) }) })
  }

  readonly host = {
    setTitle: (title: string): void => {
      this.onTitle(String(title))
      void this.#rpc.call('window', 'setTitle', [String(title)]).catch(() => undefined)
    },
    setMenus: (menus: readonly AppMenu[]): void => {
      this.#menus = Array.isArray(menus) ? [...menus] : []
      const wire: WireMenu[] = this.#menus.map((m) => ({
        id: m.id,
        label: m.label,
        items: m.items.map((it) =>
          'type' in it
            ? { type: 'separator' as const }
            : { id: it.id, label: it.label, shortcut: it.shortcut, checked: it.checked, disabled: it.disabled, action: !!it.onSelect },
        ),
      }))
      void this.#rpc.call('window', 'setMenus', [wire]).catch(() => undefined)
    },
  }

  get id(): number {
    return this.#surface.window
  }

  menuKey(keycode: number, modifiers: Modifiers, mac: boolean): boolean {
    for (const menu of this.#menus) {
      for (const item of menu.items) {
        if ('type' in item || !item.shortcut || !item.onSelect || item.disabled || item.registerShortcut === false) continue
        if (!chordMatches(item.shortcut, keycode, modifiers, mac)) continue
        const failed = (error: unknown) =>
          Log.write(Level.Error, 'acde_host', `menu ${menu.id} › ${item.id}: ${error instanceof Error ? (error.stack ?? error.message) : String(error)}`)
        try {
          void Promise.resolve(item.onSelect({ shortcut: true })).catch(failed)
        } catch (error) {
          failed(error)
        }
        return true
      }
    }
    return false
  }

  readonly api = {
    host: this.host,
    mount: (app: WindowApp) => this.#mount(app),
    setTitle: this.host.setTitle,
    setMenus: this.host.setMenus,
    ...Rpc.calls(() => this.#rpc, 'window', 'close', 'minimize', 'requestAttention', 'shortcut', 'unshortcut'),
    requestMode: (mode: WindowMode) => this.#surface.requestMode(mode),
    requestState: (state: WindowState) => this.#surface.requestState(state),
    setGrabHint: (rect: WindowRect, edges: readonly WindowEdge[] = []) =>
      this.#hints.script([rect.x, rect.y, rect.width, rect.height, edges.reduce((bits, e) => bits | WindowSelf.#EDGES[e], 0)]),
    setBackdrop: (rect: WindowRect | null, effect: BackdropEffect = {}) => {
      const r = rect ?? { x: 0, y: 0, width: 0, height: 0 }
      const k = cornerShape('setBackdrop: shape', effect.shape)
      if (typeof k === 'string') throw new TypeError(k)
      this.#surface.setBackdrop(r.x, r.y, r.width, r.height, effect.radius ?? 0, effect.blur ?? 0, effect.saturate ?? 1, effect.brightness ?? 1, k)
    },
    setMaterial: (material: MaterialName, options: MaterialOptions = {}) => this.#setMaterial(material, options),
    material: (): CurrentMaterial => this.#material,
    accent: (): string | null => this.#accent,
    wallTone: (): WallTone => this.#wallTone,
    requestActivate: () => this.#surface.requestActivate(),
    alias: (from: string, to: string) => this.#alias(from, to),
    load: (url: string, options: { history?: 'push' | 'replace' } = {}) => this.#load(url, options),
    serveScheme: (name: string, options: { standard?: boolean } = {}) => this.#serveScheme(name, options),
    reload: () => this.onLoad(null, 'replace'),
    setFrame: (frame: AppFrame, controls?: WindowControlsOptions) => this.#setFrame(frame, controls),
    setBounds: (bounds: Partial<WindowBounds>) => this.#setBounds(bounds),
    setZoom: (factor: number) => void this.onZoom(factor),
    setSizeLimits: (limits: WindowSizeLimits) => this.#setSizeLimits(limits),
    center: () => this.#geometry('center').center!(),
    show: () => this.#show(true),
    hide: () => this.#show(false),
    requestGrab: (kind: 'pointer' | 'keyboard') => this.#surface.requestGrab(kind),
    releaseGrab: (kind: 'pointer' | 'keyboard') => this.#surface.releaseGrab(kind),
    on: (name: OwnEvent, handler: (value?: unknown) => unknown) => {
      if (!Object.hasOwn(WindowSelf.#OWN, name)) throw new TypeError(`acde:window has no ${String(name)} event (${WindowSelf.EVENTS.join(', ')})`)
      const set = this.#handlers.get(name) ?? new Set()
      set.add(handler)
      this.#handlers.set(name, set)
      const waiting = name === 'request' ? this.#opening.splice(0) : []
      if (name === 'request' && this.#handing) {
        this.#handing = false
        void this.#rpc.call('window', 'requestTaken').catch(() => undefined)
      }
      if (waiting.length) globalThis.queueMicrotask(() => waiting.forEach((request) => handler(this.#received(request))))
      return () => set.delete(handler)
    },
  }

  #setMaterial(material: MaterialName, options: MaterialOptions): void {
    if (typeof material !== 'string') throw new TypeError('setMaterial: the material is a name (glass, blur or none)')
    if (typeof options !== 'object' || options === null) throw new TypeError('setMaterial: options is an object')
    const kept = Object.freeze({ ...options, ...(options.overrides && { overrides: Object.freeze({ ...options.overrides }) }) })
    const effective = this.#surface.setMaterial?.(material, kept) ?? 'none'
    this.#material = Object.freeze({ material: effective, options: kept })
  }

  useMaterial(given: WindowMaterial | null | undefined): void {
    if (!given) return
    const { name, ...options } = given
    try {
      this.#setMaterial(name, options)
    } catch (error) {
      Log.write(Level.Warn, 'acde_host', `window.material in the manifest: ${(error as Error).message}`)
    }
  }

  #mount(app: WindowApp): void {
    const root = this.#page.document.getElementById('app')
    if (!root) throw new Error('acde.window.mount: the window document has no #app')
    this.#unmount = app.mount(root, this.host)
    void this.#rpc.call('window', 'ready').catch(() => undefined)
  }

  async serve(method: string, args: unknown[]): Promise<unknown> {
    switch (method) {
      case 'beforeclose': {
        for (const handler of this.#handlers.get('beforeclose') ?? []) if ((await handler()) === false) return false
        if (!WindowSelf.unload(this.#page)) return false
        this.#unmount?.()
        this.#unmount = null
        return true
      }
      case 'request':
        return this.deliver(args[0] as Record<string, unknown>)
      case 'visible':
        return this.onVisible(args[0] === true)
      case 'minimize':
        return this.#surface.requestState('minimized')
      case 'menu': {
        const [menu, item] = args as [string, string]
        const it = this.#menus.find((m) => m.id === menu)?.items.find((x) => 'id' in x && x.id === item) as AppMenuItem | undefined
        return it?.onSelect?.({ shortcut: false })
      }
    }
    throw new Error(`a window web has no ${method}`)
  }

  static unload(page: PageLike): boolean {
    const window = page as unknown as { BeforeUnloadEvent?: typeof Event; PageTransitionEvent?: new (type: string, init?: { persisted?: boolean }) => Event }
    const BeforeUnload = window.BeforeUnloadEvent ?? page.Event
    if (!page.dispatchEvent(new BeforeUnload('beforeunload', { cancelable: true }))) return false
    if (window.PageTransitionEvent) page.dispatchEvent(new window.PageTransitionEvent('pagehide', { persisted: false }))
    page.dispatchEvent(new page.Event('unload'))
    return true
  }

  deliver(request: Record<string, unknown>): void {
    const handlers = this.#handlers.get('request')
    if (!handlers?.size) return void this.#opening.push(request)
    const received = this.#received(request)
    for (const handler of handlers) handler(received)
  }

  #received(request: Record<string, unknown>): Record<string, unknown> {
    const { entry, ...rest } = request
    const given = entry as { name?: unknown; label?: unknown; kind?: unknown; writable?: unknown } | undefined
    if ((rest['kind'] !== 'open-file' && rest['kind'] !== 'open-folder') || typeof given?.name !== 'string') return rest
    const label = typeof given.label === 'string' ? given.label : given.name
    const kind = given.kind === 'directory' ? 'directory' : 'file'
    const handle = this.handOver?.lent({ name: given.name, label, kind, writable: given.writable === true })
    return handle ? { ...rest, handle } : rest
  }

  emit(name: Exclude<OwnEvent, 'beforeclose' | 'request'>, value?: unknown): void {
    for (const handler of this.#handlers.get(name) ?? []) handler(value)
  }
}

type ModuleHost = { defineModule(url: string, exports: object): void; refuseModule?(url: string, reason: string): void }

export class RemoteBridge {
  readonly value: Record<string, unknown> = {}
  static readonly THEMES: readonly string[] = ['icons', 'sounds']
  static readonly SERVICE_EVENTS: Readonly<Record<string, readonly string[]>> = Object.fromEntries(RemoteBridge.THEMES.map((s) => [s, ['changed']]))
  readonly #services = new Set<string>()
  readonly #shapeOf = new Map<string, ServiceShape>()
  readonly #changes = new Notices()
  readonly #notices: Notices
  #shapes = ''
  readonly permits: Permits
  readonly #rpc: Rpc
  #capabilities: { update(status: CapabilityStatus): void } | null = null
  #recheck: ((capability: string) => CapabilityStatus) | null = null
  readonly #init: WebInit
  #host: ModuleHost | null = null
  readonly #waiting = new Set<string>()
  handOver: HandOver | null = null

  constructor(rpc: Rpc, init: WebInit, self: WindowSelf | null, windows: WindowList, permits = new Permits(init.tier?.approvals, init.app?.label ?? init.kind)) {
    this.#rpc = rpc
    this.#init = init
    this.permits = permits
    this.#notices = windows.notices
    for (const theme of RemoteBridge.THEMES) {
      windows.notices.on(`${theme}:changed`, (event) => this.#syncChanged(theme, 'theme', (event as { theme?: unknown }).theme))
    }
    const permissions = () => ({
      ...Rpc.calls(() => rpc, 'permissions', 'pending', 'answer', 'list', 'revoke'),
      on: windows.notices.for('permissions', ['prompt', 'answered']),
    })
    this.value['services'] = { names: () => [...this.#services], on: this.#changes.for('services', ['changed']) }
    this.replaceServices(init.services)
    const calls = Rpc.calls(() => rpc, 'apps', 'list', 'open')
    const apps = { ...calls, open: async (...args: unknown[]) => calls.open(...args.map((arg) => this.#outgoing(arg))) }
    const files = Rpc.calls(() => rpc, 'apps', 'openPath', 'handlers', 'setDefault')
    const shell = new Set<string>(init.tier?.shell ?? [])
    const globalWindows = () => ({
      ...windows.api,
      ...Rpc.calls(() => rpc, 'windows', 'kill', 'focus', 'hide', 'show', 'requestState', 'invokeMenu', 'answerDialog', 'stats', 'animate', 'shortcut',
        'unshortcut', 'place', 'addDesk', 'removeDesk', 'showDesk', 'moveToDesk', 'setWallpaper', 'screenshot'),
    })
    const tier = {
      packages: () => ({ ...Rpc.calls(() => rpc, 'packages', 'refresh', 'install', 'natives', 'runNative'), on: windows.notices.for('apps', ['changed']) }),
      launch: () => ({ ...Rpc.calls(() => rpc, 'launch', 'start', 'embed', 'close'), list: windows.api.list, on: windows.api.on }),
      session: () => ({
        own: () => init.session?.own === true,
        ...Rpc.calls(() => rpc, 'session', 'lock', 'logout', 'reboot', 'poweroff', 'others', 'switchUser'),
        ...Rpc.calls(() => rpc, 'session', 'languages', 'setLanguages', 'setLanguage', 'formats', 'setFormats'),
      }),
      desktops: () => Rpc.calls(() => rpc, 'desktops', 'list', 'choose'),
      software: () => ({
        ...Rpc.calls(() => rpc, 'software', 'state', 'refresh', 'install', 'remove', 'update', 'model', 'systemModel'),
        on: windows.notices.for('software', ['changed']),
      }),
      ime: () => ({
        ...Rpc.calls(() => rpc, 'ime', 'state', 'inputMethod', 'list', 'remove', 'clear', 'setLearning', 'setLayout', 'setVoiceKey'),
        ...Rpc.calls(() => rpc, 'ime', 'setInputMethod', 'setMode', 'setRerank'),
        ...Rpc.calls(() => rpc, 'ime', 'export', 'importRime', 'hotwords', 'setHotwords'),
        ...Rpc.calls(() => rpc, 'ime', 'options', 'setOption', 'download'),
        on: windows.notices.for('ime', ['changed']),
      }),
    }
    if (init.lock) {
      this.value['lock'] = Rpc.calls(() => rpc, 'lock', 'user', 'unlock', 'cancel', 'status', 'answer', 'recovery')
    } else if (init.kind === 'desktop') {
      const unlend = Rpc.calls(() => rpc, 'apps', 'unlend')
      this.value['apps'] = { ...apps, ...files, ...unlend, on: windows.notices.for('apps', ['changed', 'running']) }
      const events = ['download', 'notification', 'screenshot', 'shortcut', 'edge', 'gesture', 'windowmenu']
      this.value['desktop'] = { apps: async () => ({ apps: await apps.list() }), on: windows.notices.for('desktop', events) }
      this.value['windows'] = { ...globalWindows(), ...Rpc.calls(() => rpc, 'windows', 'setAside', 'setTopmost') }
      Object.assign(this.value, {
        packages: tier.packages(), launch: tier.launch(), session: tier.session(), desktops: tier.desktops(), software: tier.software(), ime: tier.ime(),
      })
      Object.assign(this.value, { open: apps.open, permissions: permissions(), ...files })
    } else {
      const caps = init.app?.capabilities ?? {}
      this.value['apps'] = { list: apps.list, open: apps.open, on: windows.notices.for('apps', ['changed']) }
      this.value['open'] = apps.open
      if (caps['openFiles']) Object.assign(this.value, { openPath: files.openPath, handlers: files.handlers })
      if (caps['launch'] || caps['slots']) this.value['launch'] = tier.launch()
      if (shell.has('windows')) this.value['windows'] = globalWindows()
      if (shell.has('packages')) this.value['packages'] = tier.packages()
      if (shell.has('session')) this.value['session'] = tier.session()
      if (shell.has('desktops')) this.value['desktops'] = tier.desktops()
      if (shell.has('setDefault')) this.value['setDefault'] = files.setDefault
      if (shell.has('permissions')) this.value['permissions'] = permissions()
      if (shell.has('software')) this.value['software'] = tier.software()
      if (shell.has('ime')) this.value['ime'] = tier.ime()
      if (shell.has('desktop')) {
        this.value['desktop'] = { apps: async () => ({ apps: await apps.list() }), on: windows.notices.for('desktop', ['download', 'notification', 'edge']) }
      }
      if (self) this.value['window'] = this.#window(self, windows)
    }
    if (init.tier?.capabilities) this.#capabilitiesOf(init.tier.capabilities)
    this.#refused = init.tier?.refused ?? {}
  }

  readonly #refused: Readonly<Record<string, string>>

  #outgoing(arg: unknown): unknown {
    const kind = typeof arg === 'object' && arg !== null ? (arg as { kind?: unknown }).kind : null
    if (kind !== 'open-file' && kind !== 'open-folder') return arg
    const { handle, lend: _lend, entry: _entry, handed: _handed, ...request } = arg as Record<string, unknown>
    if (handle === undefined) return request
    const handed = this.handOver?.handed(handle)
    if (!handed) throw new TypeError(`${kind}: the handle is not a file or folder this page was lent (picked, dropped or handed) or one inside it`)
    return { ...request, lend: [handed] }
  }

  #window(self: WindowSelf, windows: WindowList): unknown {
    const api = self.api
    const shortcut = windows.notices.for('window', WindowSelf.EVENTS)
    const on = (name: string, handler: (value?: unknown) => unknown) =>
      name === 'shortcut' ? shortcut(name, handler) : api.on(name as OwnEvent, handler)
    const value = { ...api, id: self.id, on }
    Object.defineProperty(value, 'state', { get: () => self.state, enumerable: true })
    Object.defineProperty(value, 'output', { get: () => self.output, enumerable: true })
    Object.defineProperty(value, 'bounds', { get: () => self.bounds, enumerable: true })
    Object.defineProperty(value, 'visible', { get: () => self.visible, enumerable: true })
    Object.defineProperty(value, 'frame', { get: () => self.frame, enumerable: true })
    Object.defineProperty(value, 'hostControls', { get: () => self.hostControls, enumerable: true })
    Object.defineProperty(value, 'minimizable', { get: () => self.minimizable, enumerable: true })
    Object.defineProperty(value, 'zoom', { get: () => self.zoomOf(), enumerable: true })
    return value
  }

  #capabilitiesOf(snapshot: CapabilitySnapshot): void {
    const live = CapabilityCheck.module(snapshot, (name) => this.#rpc.call('capabilities', 'request', [name]) as Promise<CapabilityStatus>)
    this.value['capabilities'] = live.module
    this.#capabilities = live
  }

  #ownCapabilities(): void {
    const { app = null, host, tier } = this.#init
    const origin: AppOrigin = { level: tier.level, system: tier.system === true }
    const modules: ReadonlySet<string> = new Set(CAPABILITY_MODULES)
    const check = new CapabilityCheck({
      platform: host.platform,
      mode: () => host.mode,
      running: (service) => this.#services.has(service),
      present: (capability) => !modules.has(capability) || capability in this.value,
      approval: (_app, _origin, capability) => this.permits.approval(capability),
    })
    this.#recheck = (capability) => check.status(capability, app, origin)
    this.#capabilitiesOf(check.snapshot(app, origin))
  }

  define(host: ModuleHost): void {
    this.#host = host
    if (!this.value['capabilities']) this.#ownCapabilities()
    for (const name of Object.keys(this.value)) this.#define(name)
    for (const [url, reason] of Object.entries(this.#refused)) if (!(url.slice('acde:'.length) in this.value)) host.refuseModule?.(url, reason)
  }

  permit(capability: string, approval: Approval, status: CapabilityStatus | null): void {
    this.permits.set(capability, approval)
    const known = status ?? this.#recheck?.(capability)
    if (known) this.#capabilities?.update(known)
    for (const name of [...this.#waiting]) this.#define(name)
  }

  #define(name: string): void {
    const host = this.#host
    if (!host) return
    if (!this.permits.usable(name)) {
      this.#waiting.add(name)
      return host.refuseModule?.(`acde:${name}`, this.permits.reason(name))
    }
    this.#waiting.delete(name)
    const value = this.permits.guard(name, this.value[name] as object)
    host.defineModule(`acde:${name}`, { [name]: value, default: value })
  }

  replaceServices(services: Readonly<Record<string, ServiceShape>>): void {
    const shapes = JSON.stringify(services)
    if (shapes === this.#shapes) return
    const before = [...this.#services]
    for (const service of before) delete this.value[service]
    this.#services.clear()
    this.#shapeOf.clear()
    for (const [service, shape] of Object.entries(services)) {
      if (service === 'services') continue
      this.#shapeOf.set(service, shape)
      this.value[service] = this.#proxy(service, shape)
      this.#services.add(service)
    }
    const first = this.#shapes === ''
    this.#shapes = shapes
    if (first) return
    const names = [...this.#services]
    const removed = before.filter((name) => !this.#services.has(name))
    for (const name of removed) this.#host?.refuseModule?.(`acde:${name}`, `acde:${name}: the service that provided it is no longer running`)
    for (const name of names) this.#define(name)
    this.#changes.emit('services:changed', { names, added: names.filter((name) => !before.includes(name)), removed })
  }

  #syncChanged(service: string, key: string, value: unknown): void {
    const shape = this.#shapeOf.get(service)
    if (shape && key in shape.sync) this.#shapeOf.set(service, { ...shape, sync: { ...shape.sync, [key]: value } })
  }

  #proxy(service: string, shape: ServiceShape): unknown {
    const methods: Record<string, unknown> = { ...shape.values }
    for (const method of shape.methods) {
      methods[method] = method in shape.sync ? () => this.#shapeOf.get(service)?.sync[method] : (...args: unknown[]) => this.#rpc.call(service, method, args)
    }
    const events = RemoteBridge.SERVICE_EVENTS[service]
    if (events) methods['on'] = this.#notices.for(service, events)
    if (!shape.callable) return methods
    const call = (...args: unknown[]) => this.#rpc.call(service, '', args)
    for (const [key, value] of Object.entries(methods)) Object.defineProperty(call, key, { value, enumerable: true, configurable: true, writable: true })
    return call
  }
}
