declare const ACDEV_RUNTIME_VERSION: string | undefined
const VERSION = typeof ACDEV_RUNTIME_VERSION === 'string' ? ACDEV_RUNTIME_VERSION : '0.0.0'
import { defineHandlers, Event, EventTarget, fire, LISTENERS, windowEvent } from '../core/event'
import { userActivation } from './activation'
import { DOMException } from '../core/exception'
import { dialogAnswer, type DialogAnswer, type DialogType } from '../core/observe'
import { G, getters, globals, host, illegal, KEY, tag } from '../core/host'
import { capturePermission, MediaDevices, Permissions } from '../media/stream'
import { idlePermission } from '../device/idle'
import { posting, transferList } from '../core/message'
import { objectUrls, URL } from '../core/url'
import { Blob } from '../core/blob'
import { NONE, NodeType } from '../native'
import type { Element } from './element'
import { scrollArgs, scrollElement, type ScrollToOptions } from './element'
import { env, frames, resolveUrl, type ClipboardBytes } from './env'
import type { Storage } from '../storage/webstorage'
import { MediaQueryListEvent } from './events'
import { beginNavigation, canRewrite, here, historyState, navigation, reloadDocument, serializeForStorage, traverseBy, updateHistory, type UserInvolvement } from './navigation'
import { HANDLER_TYPES } from './element'
import { createImageBitmap } from './bitmap'
import { rootScroll } from './layout'
import { DOMRect } from './geometry'
import { FileSystemDirectoryHandle, FileSystemFileHandle, FileSystemHandle, FileSystemWritableFileStream, showDirectoryPicker, showOpenFilePicker, showSaveFilePicker } from './picker'
import { documentId, dom, rootElementId, wrap } from './realm'
import { urlParts } from './reflect'
import { chooseNavigable, navigateChosen } from './targets'
import { computedStyle, type CSSStyleDeclaration } from './style'
import { noopenerOf, OpenedWindow } from './opened'

export const viewport = { width: 0, height: 0, scale: 1 }
export const screenSize = { width: 0, height: 0 }
const screenWidth = (): number => screenSize.width || viewport.width
const screenHeight = (): number => screenSize.height || viewport.height

export function readViewport(): void {
  const v = dom.viewport()
  viewport.width = v.width
  viewport.height = v.height
  viewport.scale = v.scale
}

export class Window extends EventTarget {}
tag(Window)

const WINDOW_HANDLERS = ['afterprint', 'beforeprint', 'beforeunload', 'hashchange', 'languagechange', 'message', 'messageerror', 'offline', 'online', 'pagehide', 'pageshow', 'popstate', 'rejectionhandled', 'storage', 'unhandledrejection', 'unload', 'devicemotion', 'deviceorientation']

function saves(url: string): boolean {
  return url.startsWith('blob:') || url.startsWith('data:')
}

function saveUrl(url: string, name: string): void {
  if (!env.download) return void host.print(1, `acde-dom: not saved (no downloads here): ${url.slice(0, 120)}`)
  const blob = url.startsWith('blob:') ? objectUrls.get(url) : undefined
  env.download({ url, name, ...(blob instanceof Blob ? { blob } : {}) })
}

function navigate(url: string, replace: boolean): void {
  const next = new URL(url, env.url)
  if (saves(next.href)) return saveUrl(next.href, '')
  beginNavigation({ url: next.href, history: replace ? 'replace' : 'auto', user: 'none' })
}

const SELF_TARGETS = new Set(['', '_self', '_parent', '_top'])
const named = new Map<string, OpenedWindow>()
const current = { window: null as unknown, name: '' }

function chosenHere(name: string): boolean {
  const lower = name.toLowerCase()
  return SELF_TARGETS.has(lower) || (lower !== '_blank' && name === current.name)
}

export function openAuxiliary(href: string, name: string, noopener: boolean): OpenedWindow | null | 'here' {
  if (href && saves(href)) {
    saveUrl(href, '')
    return null
  }
  const known = name.toLowerCase() === '_blank' ? undefined : named.get(name)
  if (known && !known.closed) {
    if (href) known.location.href = href
    return noopener ? null : known
  }
  const peer = env.open(href, noopener)
  if (peer === null) return 'here'
  const opened = new OpenedWindow(peer, current.window, (url) => resolveTarget(url, 'Location', 'href'))
  if (noopener) return null
  if (name.toLowerCase() !== '_blank') named.set(name, opened)
  return opened
}

function resolveTarget(url: string, kind: string, member: string): string {
  try {
    return new URL(url, env.url).href
  } catch {
    throw new DOMException(`Failed to set the '${member}' property on '${kind}': '${url}' is not a valid URL.`, 'SyntaxError')
  }
}

function openWindow(url: string, target: string, features: string): unknown {
  let href = ''
  if (url !== '') {
    try {
      href = new URL(url, env.url).href
    } catch {
      throw new DOMException(`Failed to execute 'open' on 'Window': Unable to open a window with invalid URL '${url}'.`, 'SyntaxError')
    }
  }
  const name = target === '' ? '_blank' : target
  const noopener = noopenerOf(features)
  const here = chosenHere(name)
  const opened = here ? 'here' : openAuxiliary(href, name, noopener)
  if (opened !== 'here') return opened
  if (href) navigate(href, false)
  return here && !noopener ? current.window : null
}

function linkNoopener(source: Element | null, target: string): boolean {
  const rel = source ? ` ${(source as unknown as { getAttribute(name: string): string | null }).getAttribute('rel') ?? ''} `.toLowerCase().replace(/[\t\n\f\r]/g, ' ') : ' '
  if (rel.includes(' noopener ') || rel.includes(' noreferrer ')) return true
  return !rel.includes(' opener ') && target.toLowerCase() === '_blank'
}

export function followLink(url: string, target: string, download: string | null, source: Element | null = null, user: UserInvolvement = 'none'): void {
  let next: URL
  try {
    next = new URL(url, env.url)
  } catch {
    return
  }
  if (download !== null && (saves(next.href) || next.origin === here().origin)) return saveUrl(next.href, download)
  if (saves(next.href)) return saveUrl(next.href, '')
  const chosen = chooseNavigable(target, next.href)
  if (!chosen) return
  if (chosen.kind === 'other') {
    const name = target.trim()
    if (!chosenHere(name) && openAuxiliary(next.href, name, linkNoopener(source, name)) !== 'here') return
  } else if (chosen.kind !== 'self') return navigateChosen(chosen, next.href)
  beginNavigation({ url: next.href, history: 'auto', user, source })
}

export class Location {
  get href(): string {
    return env.url
  }
  set href(value: string) {
    navigate(String(value), false)
  }
  assign(url: string): void {
    navigate(String(url), false)
  }
  replace(url: string): void {
    navigate(String(url), true)
  }
  reload(): void {
    reloadDocument({ user: 'none' })
  }
  toString(): string {
    return env.url
  }
  valueOf(): this {
    return this
  }
}
urlParts(Location.prototype, ['origin', 'protocol', 'host', 'hostname', 'port', 'pathname', 'search', 'hash'], here, (_, u) => navigate(u.href, false))
Object.defineProperty(Location.prototype, 'hash', {
  ...Object.getOwnPropertyDescriptor(Location.prototype, 'hash'),
  set(value: unknown) {
    const next = new URL(env.url)
    const input = String(value).replace(/^#/, '')
    next.hash = input
    navigate(input === '' ? `${next.href.replace(/#.*$/, '')}#` : next.href, false)
  },
})
getters(Location.prototype, { ancestorOrigins: () => ({ length: 0 }) })
tag(Location)

const REPLACEABLE = new Set([
  'self', 'frames', 'parent', 'event', 'length', 'clientInformation', 'screen', 'visualViewport', 'origin', 'devicePixelRatio',
  'innerWidth', 'innerHeight', 'outerWidth', 'outerHeight', 'screenX', 'screenY', 'screenLeft', 'screenTop', 'scrollX', 'scrollY',
  'pageXOffset', 'pageYOffset',
])

export class History {
  scrollRestoration = 'auto'

  get length(): number {
    return historyState.length
  }
  get state(): unknown {
    return historyState.state
  }

  #url(method: string, url: string | URL | null | undefined): string {
    if (url === null || url === undefined) return env.url
    let next: URL
    try {
      next = new URL(String(url), env.url)
    } catch {
      throw new DOMException(`Failed to execute '${method}' on 'History': A history state object with URL '${String(url)}' cannot be created in a document with origin '${here().origin}' and URL '${env.url}'.`, 'SecurityError')
    }
    if (!canRewrite(next, here())) throw new DOMException(`Failed to execute '${method}' on 'History': A history state object with URL '${next.href}' cannot be created in a document with origin '${here().origin}' and URL '${env.url}'.`, 'SecurityError')
    return next.href
  }

  pushState(state: unknown, _unused: string, url?: string | URL | null): void {
    this.#update('pushState', state, url, 'push')
  }

  replaceState(state: unknown, _unused: string, url?: string | URL | null): void {
    this.#update('replaceState', state, url, 'replace')
  }

  #update(method: string, state: unknown, url: string | URL | null | undefined, type: 'push' | 'replace'): void {
    const classic = serializeForStorage(state)
    const href = this.#url(method, url)
    updateHistory(href, type, classic)
  }

  go(delta = 0): void {
    const steps = Math.trunc(Number(delta)) || 0
    if (steps === 0) return reloadDocument({ user: 'none' })
    traverseBy(steps, 'none')
  }

  back(): void {
    this.go(-1)
  }

  forward(): void {
    this.go(1)
  }
}
tag(History)

const watched = new Set<MediaQueryList>()
let recheckList: (list: MediaQueryList) => void

export class MediaQueryList extends EventTarget {
  readonly #media: string
  #last: boolean | null = null

  constructor(media: string) {
    super()
    this.#media = media
  }

  get media(): string {
    return this.#media
  }

  get matches(): boolean {
    const now = dom.matchMedia(this.#media)
    this.#last = now
    return now
  }

  override addEventListener(type: string, callback: unknown, options?: unknown): void {
    if (type === 'change') {
      if (this.#last === null) this.#last = dom.matchMedia(this.#media)
      watched.add(this)
    }
    super.addEventListener(type, callback, options)
  }

  override removeEventListener(type: string, callback: unknown, options?: unknown): void {
    super.removeEventListener(type, callback, options)
    if (!this[LISTENERS]?.has('change')) watched.delete(this)
  }

  addListener(callback: unknown): void {
    this.addEventListener('change', callback)
  }

  removeListener(callback: unknown): void {
    this.removeEventListener('change', callback)
  }

  get onchange(): unknown {
    return this.#onchange
  }
  set onchange(value: unknown) {
    if (this.#onchange) this.removeEventListener('change', this.#onchange)
    this.#onchange = typeof value === 'function' ? value : null
    if (this.#onchange) this.addEventListener('change', this.#onchange)
  }
  #onchange: unknown = null

  static {
    recheckList = (list) => {
      if (!list[LISTENERS]?.has('change')) return void watched.delete(list)
      const now = dom.matchMedia(list.#media)
      if (now === list.#last) return
      list.#last = now
      fire(list, new MediaQueryListEvent('change', { media: list.#media, matches: now }))
    }
  }
}
tag(MediaQueryList)

export function mediaChanged(): void {
  for (const list of [...watched]) recheckList(list)
}

let nextFrame = 1
let pending = new Map<number, (time: number) => void>()

export function requestAnimationFrame(callback: (time: number) => void): number {
  if (typeof callback !== 'function') throw new TypeError("Failed to execute 'requestAnimationFrame' on 'Window': The callback provided as parameter 1 is not a function.")
  const id = nextFrame++
  pending.set(id, callback)
  frames.request()
  return id
}

export function cancelAnimationFrame(id: number): void {
  pending.delete(id)
}

export function runAnimationFrames(time: number, report: (error: unknown) => void): void {
  if (pending.size === 0) return
  const batch = pending
  pending = new Map()
  for (const callback of batch.values()) {
    try {
      callback(time)
    } catch (error) {
      report(error)
    }
  }
}

export function framesPending(): boolean {
  return pending.size > 0
}

export class Clipboard extends EventTarget {
  readText(): Promise<string> {
    return env.clipboard ? env.clipboard.readText() : Promise.reject(new DOMException('Read permission denied.', 'NotAllowedError'))
  }
  writeText(text: string): Promise<void> {
    return env.clipboard ? env.clipboard.writeText(String(text)) : Promise.reject(new DOMException('Write permission denied.', 'NotAllowedError'))
  }
  async read(): Promise<ClipboardItem[]> {
    const access = env.clipboard
    if (!access) throw new DOMException('Read permission denied.', 'NotAllowedError')
    const parts: Record<string, Blob> = {}
    for (const type of await access.types()) {
      const data = await access.read(type)
      if (data) parts[type] = new Blob([Uint8Array.from(data)], { type })
    }
    return Object.keys(parts).length ? [new ClipboardItem(parts)] : []
  }
  async write(items: readonly ClipboardItem[]): Promise<void> {
    const access = env.clipboard
    if (!access) throw new DOMException('Write permission denied.', 'NotAllowedError')
    const item = items[0]
    if (!item) return access.write([])
    const entries: ClipboardBytes[] = []
    for (const type of item.types) {
      if (!ClipboardItem.supports(type)) throw new DOMException(`Type ${type} not supported on write.`, 'NotAllowedError')
      entries.push({ type, data: await (await item.getType(type)).bytes() })
    }
    return access.write(entries)
  }
}
tag(Clipboard)

type ClipboardItemValue = string | Blob
type PresentationStyle = 'unspecified' | 'inline' | 'attachment'

export class ClipboardItem {
  static readonly #SUPPORTED = new Set(['text/plain', 'image/png', 'text/uri-list'])
  readonly #parts: Map<string, ClipboardItemValue | PromiseLike<ClipboardItemValue>>
  readonly presentationStyle: PresentationStyle

  constructor(items: Record<string, ClipboardItemValue | PromiseLike<ClipboardItemValue>>, options?: { presentationStyle?: PresentationStyle }) {
    const entries = Object.entries(items ?? {})
    if (!entries.length) throw new TypeError("Failed to construct 'ClipboardItem': Empty dictionary argument")
    this.#parts = new Map(entries)
    this.presentationStyle = options?.presentationStyle ?? 'unspecified'
  }

  get types(): readonly string[] {
    return Object.freeze([...this.#parts.keys()])
  }

  async getType(type: string): Promise<Blob> {
    if (!this.#parts.has(type)) throw new DOMException(`The type '${type}' was not found`, 'NotFoundError')
    const value = await this.#parts.get(type)!
    return typeof value === 'string' ? new Blob([value], { type }) : value
  }

  static supports(type: string): boolean {
    return ClipboardItem.#SUPPORTED.has(String(type))
  }
}
tag(ClipboardItem)

export class Notification extends EventTarget {
  static get permission(): string {
    return env.notify ? 'granted' : 'denied'
  }
  static requestPermission(callback?: (permission: string) => void): Promise<string> {
    const permission = env.notify ? 'granted' : 'denied'
    if (typeof callback === 'function') host.setTimer(0, () => callback(permission))
    return Promise.resolve(permission)
  }

  readonly title: string
  readonly body: string
  readonly tag: string
  readonly icon: string
  readonly data: unknown

  constructor(title: string, options: { body?: string; tag?: string; icon?: string; data?: unknown } = {}) {
    super()
    if (arguments.length === 0) throw new TypeError("Failed to construct 'Notification': 1 argument required, but only 0 present.")
    this.title = String(title)
    this.body = String(options?.body ?? '')
    this.tag = String(options?.tag ?? '')
    this.icon = options?.icon ? resolveUrl(String(options.icon)) : ''
    this.data = options?.data ?? null
    const notify = env.notify
    if (notify) notify({ title: this.title, body: this.body, icon: this.icon, tag: this.tag })
    host.setTimer(0, () => fire(this, new Event(notify ? 'show' : 'error')))
  }

  close(): void {}
}
defineHandlers(Notification.prototype, ['click', 'close', 'error', 'show'])
getters(Notification, { maxActions: 0 })
tag(Notification)

export interface NavigatorOptions {
  readonly language?: string
  readonly languages?: readonly string[]
  readonly hardwareConcurrency?: number
  readonly userAgent?: string
  readonly platform?: string
}

const navigatorLanguages = new WeakMap<Navigator, { language?: string; languages?: readonly string[] }>()
const navigatorStorage = new WeakMap<Navigator, object>()

export function setNavigatorStorage(navigator: Navigator, storage: object): void {
  navigatorStorage.set(navigator, storage)
}

export function setNavigatorLanguages(navigator: Navigator, languages: { language?: string; languages?: readonly string[] }): boolean {
  const before = navigatorLanguages.get(navigator) ?? {}
  if (before.language === languages.language && (before.languages ?? []).join() === (languages.languages ?? []).join()) return false
  navigatorLanguages.set(navigator, { language: languages.language, languages: languages.languages ? [...languages.languages] : undefined })
  return true
}

function permissionState(name: string): string {
  switch (name) {
    case 'camera':
    case 'microphone':
      return capturePermission(name)
    case 'idle-detection':
      return idlePermission()
    case 'screen-wake-lock':
      return 'wakeLock' in Navigator.prototype ? 'granted' : 'denied'
    case 'notifications':
      return env.notify ? 'granted' : 'denied'
    case 'persistent-storage':
      return 'granted'
    case 'clipboard-read':
    case 'clipboard-write':
      return env.clipboard ? 'granted' : 'denied'
    default:
      return 'denied'
  }
}

function asked(kind: DialogType, message: string, value: string | null): DialogAnswer | null {
  return dialogAnswer(kind, message, value) ?? env.dialog?.(kind, message, value) ?? null
}

export type TitlebarArea = readonly [x: number, y: number, width: number, height: number]

const TITLEBAR_ENVIRONMENT = ['titlebar-area-x', 'titlebar-area-y', 'titlebar-area-width', 'titlebar-area-height'] as const

export interface WindowControlsOverlayGeometryChangeEventInit extends EventInit {
  titlebarAreaRect: DOMRect
  visible?: boolean
}

export class WindowControlsOverlayGeometryChangeEvent extends Event {
  readonly titlebarAreaRect: DOMRect
  readonly visible: boolean

  constructor(type: string, init: WindowControlsOverlayGeometryChangeEventInit) {
    if (!(init?.titlebarAreaRect instanceof DOMRect)) throw new TypeError("WindowControlsOverlayGeometryChangeEvent: init.titlebarAreaRect is a DOMRect")
    super(type, init)
    this.titlebarAreaRect = init.titlebarAreaRect
    this.visible = init.visible ?? false
  }
}
tag(WindowControlsOverlayGeometryChangeEvent)

export class WindowControlsOverlay extends EventTarget {
  #area: TitlebarArea | null = null

  constructor(token?: unknown) {
    illegal(token)
    super()
  }

  get visible(): boolean {
    return this.#area !== null
  }

  getTitlebarAreaRect(): DOMRect {
    return new DOMRect(...(this.#area ?? [0, 0, 0, 0]))
  }

  static set(overlay: WindowControlsOverlay, area: TitlebarArea | null): void {
    const same = area === null ? overlay.#area === null : overlay.#area?.every((n, i) => n === area[i])
    if (same) return
    overlay.#area = area === null ? null : [...area]
    for (const [i, name] of TITLEBAR_ENVIRONMENT.entries()) dom.setEnvironment(name, area === null ? null : `${area[i]}px`)
    const init = { titlebarAreaRect: overlay.getTitlebarAreaRect(), visible: overlay.visible }
    fire(overlay, new WindowControlsOverlayGeometryChangeEvent('geometrychange', init))
  }

  static create(): WindowControlsOverlay {
    return new WindowControlsOverlay(KEY)
  }
}
tag(WindowControlsOverlay)
defineHandlers(WindowControlsOverlay.prototype, ['geometrychange'])

export class Navigator {
  readonly #options: NavigatorOptions
  readonly #clipboard = new Clipboard()
  readonly #media = new MediaDevices()
  readonly #permissions = new Permissions(KEY, (name) => permissionState(name))
  readonly #overlay = WindowControlsOverlay.create()

  constructor(options: NavigatorOptions) {
    this.#options = options
    navigatorLanguages.set(this, { language: options.language, languages: options.languages })
  }

  get userAgent(): string {
    return this.#options.userAgent ?? `Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) acde/${VERSION}`
  }
  get platform(): string {
    return this.#options.platform ?? 'Linux x86_64'
  }
  get appVersion(): string {
    return this.userAgent.replace(/^Mozilla\//, '')
  }
  get language(): string {
    return navigatorLanguages.get(this)?.language ?? this.languages[0] ?? 'en-US'
  }
  get languages(): readonly string[] {
    return Object.freeze([...(navigatorLanguages.get(this)?.languages ?? ['en-US', 'en'])])
  }
  get hardwareConcurrency(): number {
    return this.#options.hardwareConcurrency ?? 4
  }
  get clipboard(): Clipboard {
    return this.#clipboard
  }
  get storage(): object | undefined {
    return navigatorStorage.get(this)
  }
  get mediaDevices(): MediaDevices {
    return this.#media
  }
  get permissions(): Permissions {
    return this.#permissions
  }
  get windowControlsOverlay(): WindowControlsOverlay {
    return this.#overlay
  }
  javaEnabled(): boolean {
    return false
  }
  sendBeacon(): boolean {
    return false
  }
  vibrate(): boolean {
    return false
  }
  share(): Promise<never> {
    return Promise.reject(new DOMException('Share is not supported', 'NotAllowedError'))
  }
  canShare(): boolean {
    return false
  }
  getGamepads(): unknown[] {
    return []
  }
}
getters(Navigator.prototype, {
  appName: 'Netscape', appCodeName: 'Mozilla', product: 'Gecko', productSub: '20030107', vendor: '', vendorSub: '',
  onLine: true, cookieEnabled: true, deviceMemory: 8, maxTouchPoints: 0, pdfViewerEnabled: false, webdriver: false, doNotTrack: null,
  userActivation: () => userActivation,
  mimeTypes: () => ({ length: 0 }),
  plugins: () => ({ length: 0 }),
})
tag(Navigator)

export class ScreenOrientation extends EventTarget {
  get type(): string {
    return screenWidth() >= screenHeight() ? 'landscape-primary' : 'portrait-primary'
  }
  lock(): Promise<never> {
    return Promise.reject(new DOMException('Orientation lock is not supported', 'NotSupportedError'))
  }
  unlock(): void {}
}
getters(ScreenOrientation.prototype, { angle: 0 })
tag(ScreenOrientation)

export class Screen extends EventTarget {
  readonly orientation = new ScreenOrientation()
}
getters(Screen.prototype, { width: screenWidth, height: screenHeight, availWidth: screenWidth, availHeight: screenHeight, availLeft: 0, availTop: 0, colorDepth: 24, pixelDepth: 24, isExtended: false })
tag(Screen)

export class VisualViewport extends EventTarget {}
getters(VisualViewport.prototype, { width: () => viewport.width, height: () => viewport.height, offsetLeft: 0, offsetTop: 0, pageLeft: () => rootScroll(0), pageTop: () => rootScroll(1), scale: 1 })
defineHandlers(VisualViewport.prototype, ['resize', 'scroll', 'scrollend'])
tag(VisualViewport)

function scrollViewport(x: number | null, y: number | null, smooth: boolean): void {
  const root = wrap<Element>(rootElementId())
  if (root) scrollElement(root, x, y, smooth)
}

function scrollWindow(x?: number | ScrollToOptions, y?: number): void {
  scrollViewport(...scrollArgs(x, y))
}

interface WindowParts {
  readonly document: object
  readonly location: Location
  readonly history: History
  readonly navigator: Navigator
  readonly screen: Screen
  readonly visualViewport: VisualViewport
  readonly localStorage: Storage
  readonly sessionStorage: Storage
  readonly customElements: object
  readonly getSelection: () => unknown
  readonly parent: unknown
}

function namedProperties(): object {
  const named = (key: string | symbol): Element | null => {
    if (typeof key !== 'string' || !key) return null
    const id = dom.namedElement(key)
    return id === NONE ? null : wrap<Element>(id)
  }
  const target = Object.create(EventTarget.prototype, { [Symbol.toStringTag]: { value: 'WindowProperties', configurable: true } }) as object
  return new Proxy(target, {
    get: (object, key, receiver) => (key in object ? Reflect.get(object, key, receiver) : (named(key) ?? undefined)),
    has: (object, key) => key in object || named(key) !== null,
    getOwnPropertyDescriptor: (object, key) => {
      const own = Reflect.getOwnPropertyDescriptor(object, key)
      if (own || key in object) return own
      const element = named(key)
      return element ? { value: element, writable: true, enumerable: false, configurable: true } : undefined
    },
  })
}

export function installWindow(global: typeof globalThis, parts: WindowParts): void {
  Object.setPrototypeOf(Window.prototype, namedProperties())
  Object.setPrototypeOf(global, Window.prototype)
  const self = () => global
  current.window = global
  const getters: Record<string, () => unknown> = {
    window: self,
    self,
    frames: self,
    parent: () => parts.parent ?? global,
    top: () => parts.parent ?? global,
    document: () => parts.document,
    location: () => parts.location,
    history: () => parts.history,
    navigation: () => navigation,
    navigator: () => parts.navigator,
    clientInformation: () => parts.navigator,
    screen: () => parts.screen,
    visualViewport: () => parts.visualViewport,
    localStorage: () => parts.localStorage,
    sessionStorage: () => parts.sessionStorage,
    customElements: () => parts.customElements,
    event: windowEvent,
    opener: () => null,
    frameElement: () => null,
    closed: () => false,
    length: () => 0,
    origin: () => (env.opaqueOrigin ? 'null' : here().origin),
    isSecureContext: () => true,
    crossOriginIsolated: () => false,
    devicePixelRatio: () => viewport.scale,
    innerWidth: () => viewport.width,
    innerHeight: () => viewport.height,
    outerWidth: () => viewport.width,
    outerHeight: () => viewport.height,
    screenX: () => 0,
    screenY: () => 0,
    screenLeft: () => 0,
    screenTop: () => 0,
    scrollX: () => rootScroll(0),
    scrollY: () => rootScroll(1),
    pageXOffset: () => rootScroll(0),
    pageYOffset: () => rootScroll(1),
  }
  const replace = (name: string) => (value: unknown) => Object.defineProperty(global, name, { value, writable: true, enumerable: true, configurable: true })
  for (const [name, get] of Object.entries(getters)) {
    const set = name === 'location' ? (v: string) => parts.location.assign(v) : REPLACEABLE.has(name) ? replace(name) : undefined
    Object.defineProperty(global, name, { get, set, enumerable: true, configurable: true })
  }
  Object.defineProperty(global, 'name', { get: () => current.name, set: (v: string) => void (current.name = String(v)), enumerable: true, configurable: true })
  let status = ''
  Object.defineProperty(global, 'status', { get: () => status, set: (v: string) => void (status = String(v)), enumerable: true, configurable: true })
  const bar = { visible: true }
  for (const key of ['menubar', 'toolbar', 'statusbar', 'locationbar', 'personalbar', 'scrollbars']) Object.defineProperty(global, key, { value: bar, enumerable: true, configurable: true })
  globals(global, {
    getComputedStyle: (element: Element, pseudo?: string | null): CSSStyleDeclaration => {
      if (!element || (element as unknown as { nodeType?: number }).nodeType !== NodeType.Element) throw new TypeError("Failed to execute 'getComputedStyle' on 'Window': parameter 1 is not of type 'Element'.")
      const p = pseudo ? String(pseudo) : ''
      return computedStyle(element, p === '::before' || p === ':before' ? '::before' : p === '::after' || p === ':after' ? '::after' : '')
    },
    matchMedia: (query: string) => new MediaQueryList(String(query)),
    requestAnimationFrame,
    cancelAnimationFrame,
    getSelection: parts.getSelection,
    Notification,
    showOpenFilePicker,
    showSaveFilePicker,
    showDirectoryPicker,
    FileSystemHandle,
    FileSystemFileHandle,
    FileSystemDirectoryHandle,
    FileSystemWritableFileStream,
    scroll: scrollWindow,
    scrollTo: scrollWindow,
    scrollBy: (x?: number | ScrollToOptions, y?: number) => {
      const [dx, dy, smooth] = scrollArgs(x, y, true)
      scrollViewport(rootScroll(0) + dx!, rootScroll(1) + dy!, smooth)
    },
    postMessage: (message: unknown, origin?: unknown, transfer?: unknown) => {
      const { data, ports } = posting(message, transferList(typeof origin === 'object' && origin !== null ? origin : transfer))
      host.setTimer(0, () => {
        const MessageEvent = G['MessageEvent'] as new (type: string, init: object) => Event
        fire(global as unknown as EventTarget, new MessageEvent('message', { data, origin: here().origin, source: global, ports: [...ports] }))
      })
    },
    alert: (message: unknown = '') => {
      const text = String(message)
      if (asked('alert', text, null)) return
      if (env.alert) env.alert(text)
      else host.print(0, `alert: ${text}`)
    },
    confirm: (message: unknown = '') => {
      const text = String(message)
      const answer = asked('confirm', text, null)
      if (answer) return answer.accept
      host.print(0, `confirm: ${text} (answered no)`)
      return false
    },
    prompt: (message: unknown = '', defaultValue: unknown = '') => {
      const text = String(message), value = String(defaultValue)
      const answer = asked('prompt', text, value)
      if (answer) return answer.accept ? (answer.text ?? value) : null
      host.print(0, `prompt: ${text} (answered nothing)`)
      return null
    },
    print: () => {},
    stop: () => {},
    focus: () => {},
    blur: () => {},
    moveTo: () => {},
    moveBy: () => {},
    resizeTo: () => {},
    resizeBy: () => {},
    open: (url?: unknown, target?: unknown, features?: unknown) =>
      openWindow(url === undefined ? '' : String(url), target === undefined ? '_blank' : String(target), features === undefined ? '' : String(features)),
    close: () => env.close(),
    captureEvents: () => {},
    releaseEvents: () => {},
    createImageBitmap,
  })
  defineHandlers(global, [...HANDLER_TYPES, ...WINDOW_HANDLERS])
}
