import { AbortController, type AbortSignal } from '../core/abort'
import { forStorage } from '../core/clone'
import { base64, unbase64 } from '../core/encoding'
import { defineHandlers, ErrorEvent, Event, eventCancel, eventDispatching, EventTarget, fire, type EventInit } from '../core/event'
import { DOMException } from '../core/exception'
import { G, host, illegal, KEY, tag } from '../core/host'
import { cloneFailure } from '../core/message'
import { appSchemes } from '../core/schemes'
import { URL } from '../core/url'
import { NONE } from '../native'
import type { Element } from './element'
import { scrollElement } from './element'
import { env } from './env'
import { HashChangeEvent, PopStateEvent } from './events'
import { focus, focusedElement, setFocus } from './focus'
import { rootScroll } from './layout'
import type { PostResource } from './submission'
import { documentId, dom, rootElementId, wrap } from './realm'

export type NavigationType = 'push' | 'replace' | 'reload' | 'traverse'
export type HistoryHandling = 'auto' | 'push' | 'replace'
export type UserInvolvement = 'none' | 'activation' | 'browser UI'

export interface HandedEntry {
  readonly url: string
  readonly key: string
  readonly id: string
  readonly doc: string
  readonly classic: string | null
  readonly state: string | null
  readonly scroll?: readonly [number, number] | null
  readonly resource?: { readonly body: string; readonly type: string } | null
}

export interface SessionHandoff {
  readonly entries: readonly HandedEntry[]
  readonly index: number
  readonly type: NavigationType
  readonly from: HandedEntry | null
}

class SessionEntry {
  url: string
  readonly key: string
  readonly id: string
  doc: string
  classic: Uint8Array | null
  state: Uint8Array | null
  scroll: [number, number] | null
  resource: PostResource | null = null

  constructor(url: string, key: string, doc: string, classic: Uint8Array | null, state: Uint8Array | null, id = host.randomUUID()) {
    this.url = url
    this.key = key
    this.id = id
    this.doc = doc
    this.classic = classic
    this.state = state
    this.scroll = null
  }

  static from(handed: HandedEntry): SessionEntry {
    const entry = new SessionEntry(handed.url, handed.key, handed.doc, bytes(handed.classic), bytes(handed.state), handed.id)
    entry.scroll = handed.scroll ? [handed.scroll[0], handed.scroll[1]] : null
    const body = handed.resource ? bytes(handed.resource.body) : null
    entry.resource = handed.resource && body ? { body, type: handed.resource.type } : null
    return entry
  }

  hand(): HandedEntry {
    return {
      url: this.url,
      key: this.key,
      id: this.id,
      doc: this.doc,
      classic: this.classic && base64(this.classic),
      state: this.state && base64(this.state),
      scroll: this.scroll,
      resource: this.resource && { body: base64(this.resource.body), type: this.resource.type },
    }
  }
}

function bytes(text: string | null | undefined): Uint8Array | null {
  return typeof text === 'string' ? unbase64(text) : null
}

export function serializeForStorage(value: unknown): Uint8Array {
  try {
    return forStorage(() => host.serialize(value))
  } catch (error) {
    throw cloneFailure(error)
  }
}

function deserialize(bytes: Uint8Array | null): unknown {
  return bytes ? host.deserialize(bytes) : undefined
}

let ownKey = ''
function documentKey(): string {
  return (ownKey ||= host.randomUUID())
}

const session = {
  entries: [] as SessionEntry[],
  index: 0,
  classic: { of: null as SessionEntry | null, value: null as unknown },
}

let parsedFrom = ''
let parsed: URL | null = null

export function here(): URL {
  if (parsedFrom !== env.url || !parsed) {
    parsed = new URL(env.url)
    parsedFrom = env.url
  }
  return parsed
}

function current(): SessionEntry {
  return session.entries[session.index]!
}

export const historyState = {
  get length(): number {
    return session.entries.length
  },
  get state(): unknown {
    const entry = current()
    if (session.classic.of !== entry) {
      session.classic.of = entry
      session.classic.value = entry.classic ? host.deserialize(entry.classic) : null
    }
    return session.classic.value
  },
}

export function startSession(handoff: SessionHandoff | null | undefined): void {
  const url = env.url
  let type: NavigationType = 'push'
  let from: SessionEntry | null = null
  if (handoff && handoff.entries.length && handoff.index >= 0 && handoff.index < handoff.entries.length) {
    session.entries = handoff.entries.map((e) => SessionEntry.from(e))
    session.index = handoff.index
    type = handoff.type
    from = handoff.from ? SessionEntry.from(handoff.from) : null
    const entry = current()
    entry.url = url
    entry.doc = documentKey()
  } else {
    session.entries = [new SessionEntry(url, host.randomUUID(), documentKey(), null, null)]
    session.index = 0
  }
  navInit(navigation, type, from)
}

export function handoff(entries: SessionEntry[], index: number, type: NavigationType, from: SessionEntry | null): SessionHandoff {
  return { entries: entries.map((e) => e.hand()), index, type, from: from && from.hand() }
}

function sameOrigin(a: string, b: string): boolean {
  try {
    const x = new URL(a).origin
    return x !== 'null' && x === new URL(b).origin
  } catch {
    return false
  }
}

function fragmentOf(href: string): string | null {
  const at = href.indexOf('#')
  return at < 0 ? null : href.slice(at + 1)
}

function withoutFragment(url: URL): string {
  return url.hash ? url.href.slice(0, -url.hash.length).replace(/#$/, '') : url.href.replace(/#$/, '')
}

export function canRewrite(target: URL, document: URL): boolean {
  if (target.protocol !== document.protocol || target.username !== document.username || target.password !== document.password) return false
  if (target.host !== document.host || target.port !== document.port) return false
  if (target.protocol === 'http:' || target.protocol === 'https:' || appSchemes.standard(target.protocol)) return true
  if (target.protocol === 'file:') return target.pathname === document.pathname
  return target.pathname === document.pathname && target.search === document.search
}

function eventsDisabled(): boolean {
  return env.opaqueOrigin
}

function scrollViewport(x: number, y: number): void {
  const root = wrap<Element>(rootElementId())
  if (root) scrollElement(root, x, y, false)
}

export function scrollToFragment(hash: string): void {
  let fragment = hash.replace(/^#/, '')
  try {
    fragment = decodeURIComponent(fragment)
  } catch {
  }
  let id = fragment ? dom.getElementById(fragment) : NONE
  if (id === NONE && fragment) id = dom.querySelectorAll(documentId, 'a[name]').find((a) => dom.getAttribute(a, 'name') === fragment) ?? NONE
  if (id !== NONE) return (wrap<Element>(id) as unknown as { scrollIntoView(options: object): void }).scrollIntoView({ block: 'start' })
  if (!fragment || fragment.toLowerCase() === 'top') scrollViewport(0, 0)
}

function keepScroll(entry: SessionEntry): void {
  entry.scroll = [rootScroll(0), rootScroll(1)]
}

function restoreScroll(entry: SessionEntry): void {
  if (entry.scroll) scrollViewport(entry.scroll[0], entry.scroll[1])
}

class Tracker {
  readonly key: string | null
  readonly info: unknown
  readonly state: Uint8Array | null
  committedTo: NavigationHistoryEntry | null = null
  readonly committed: Promise<NavigationHistoryEntry>
  readonly finished: Promise<NavigationHistoryEntry>
  #commit!: (entry: NavigationHistoryEntry) => void
  #rejectCommit!: (error: unknown) => void
  #finish!: (entry: NavigationHistoryEntry) => void
  #rejectFinish!: (error: unknown) => void
  #settledCommit = false

  constructor(key: string | null, info: unknown, state: Uint8Array | null) {
    this.key = key
    this.info = info
    this.state = state
    this.committed = new Promise((resolve, reject) => {
      this.#commit = resolve
      this.#rejectCommit = reject
    })
    this.finished = new Promise((resolve, reject) => {
      this.#finish = resolve
      this.#rejectFinish = reject
    })
    this.finished.catch(() => {})
  }

  result(): NavigationResult {
    return { committed: this.committed, finished: this.finished }
  }

  commitTo(entry: NavigationHistoryEntry): void {
    if (this.#settledCommit) return
    this.committedTo = entry
    if (this.state) sheOf(entry).state = this.state
    this.#settledCommit = true
    this.#commit(entry)
  }

  resolve(): void {
    if (this.committedTo) this.#finish(this.committedTo)
  }

  reject(error: unknown): void {
    if (!this.#settledCommit) {
      this.#settledCommit = true
      this.#rejectCommit(error)
    }
    this.#rejectFinish(error)
  }
}

export interface NavigationResult {
  committed: Promise<NavigationHistoryEntry>
  finished: Promise<NavigationHistoryEntry>
}

function earlyError(error: unknown): NavigationResult {
  const committed = Promise.reject(error)
  const finished = Promise.reject(error)
  return { committed, finished }
}

const entryOf = new WeakMap<NavigationHistoryEntry, SessionEntry>()

function sheOf(wrapper: NavigationHistoryEntry): SessionEntry {
  const entry = entryOf.get(wrapper)
  if (!entry) throw new TypeError('Illegal invocation')
  return entry
}

export class NavigationHistoryEntry extends EventTarget {
  constructor(token: unknown, entry: SessionEntry) {
    illegal(token)
    super()
    entryOf.set(this, entry)
  }

  get url(): string | null {
    return sheOf(this).url
  }
  get key(): string {
    return sheOf(this).key
  }
  get id(): string {
    return sheOf(this).id
  }
  get index(): number {
    return navList(navigation).indexOf(this)
  }
  get sameDocument(): boolean {
    return sheOf(this).doc === documentKey()
  }
  getState(): unknown {
    return deserialize(sheOf(this).state)
  }
}
defineHandlers(NavigationHistoryEntry.prototype, ['dispose'])
tag(NavigationHistoryEntry)

interface Destination {
  url: URL
  entry: NavigationHistoryEntry | null
  state: Uint8Array | null
  sameDocument: boolean
}

export class NavigationDestination {
  readonly #d: Destination

  constructor(token: unknown, destination: Destination) {
    illegal(token)
    this.#d = destination
  }

  get url(): string {
    return this.#d.url.href
  }
  get key(): string {
    return this.#d.entry?.key ?? ''
  }
  get id(): string {
    return this.#d.entry?.id ?? ''
  }
  get index(): number {
    return this.#d.entry?.index ?? -1
  }
  get sameDocument(): boolean {
    return this.#d.sameDocument
  }
  getState(): unknown {
    return deserialize(this.#d.state)
  }
}
tag(NavigationDestination)

export class NavigationTransition {
  readonly #type: NavigationType
  readonly #from: NavigationHistoryEntry
  readonly #to: NavigationDestination
  readonly #committed: Promise<undefined>
  readonly #finished: Promise<undefined>

  constructor(token: unknown, type: NavigationType, from: NavigationHistoryEntry, to: NavigationDestination, committed: Promise<undefined>, finished: Promise<undefined>) {
    illegal(token)
    this.#type = type
    this.#from = from
    this.#to = to
    this.#committed = committed
    this.#finished = finished
  }

  get navigationType(): NavigationType {
    return this.#type
  }
  get from(): NavigationHistoryEntry {
    return this.#from
  }
  get to(): NavigationDestination {
    return this.#to
  }
  get committed(): Promise<undefined> {
    return this.#committed
  }
  get finished(): Promise<undefined> {
    return this.#finished
  }
}
tag(NavigationTransition)

export class NavigationActivation {
  readonly #from: NavigationHistoryEntry | null
  readonly #entry: NavigationHistoryEntry
  readonly #type: NavigationType

  constructor(token: unknown, from: NavigationHistoryEntry | null, entry: NavigationHistoryEntry, type: NavigationType) {
    illegal(token)
    this.#from = from
    this.#entry = entry
    this.#type = type
  }

  get from(): NavigationHistoryEntry | null {
    return this.#from
  }
  get entry(): NavigationHistoryEntry {
    return this.#entry
  }
  get navigationType(): NavigationType {
    return this.#type
  }
}
tag(NavigationActivation)

type Interception = 'none' | 'intercepted' | 'committed' | 'scrolled' | 'finished'
type Handler = () => unknown
type PrecommitHandler = (controller: NavigationPrecommitController) => unknown
type Behavior = 'after-transition' | 'manual'

interface NavigateEventInit extends EventInit {
  navigationType?: NavigationType
  destination: NavigationDestination
  canIntercept?: boolean
  userInitiated?: boolean
  hashChange?: boolean
  signal: AbortSignal
  formData?: unknown
  downloadRequest?: string | null
  info?: unknown
  hasUAVisualTransition?: boolean
  sourceElement?: Element | null
}

interface Interceptor {
  state: Interception
  handlers: Handler[]
  precommit: PrecommitHandler[]
  focusReset: Behavior | null
  scroll: Behavior | null
  destination: Destination
  type: NavigationType
  info: unknown
  live: boolean
}

const interceptors = new WeakMap<NavigateEvent, Interceptor>()

function enumValue<T extends string>(value: unknown, allowed: readonly T[], name: string): T {
  const text = String(value)
  if (!allowed.includes(text as T)) throw new TypeError(`Failed to read the '${name}' property: The provided value '${text}' is not a valid enum value.`)
  return text as T
}

export class NavigateEvent extends Event {
  readonly #navigationType: NavigationType
  readonly #destination: NavigationDestination
  readonly #canIntercept: boolean
  readonly #userInitiated: boolean
  readonly #hashChange: boolean
  readonly #signal: AbortSignal
  readonly #formData: unknown
  readonly #downloadRequest: string | null
  readonly #info: unknown
  readonly #hasUAVisualTransition: boolean
  readonly #sourceElement: Element | null

  constructor(type: string, init: NavigateEventInit) {
    if (arguments.length < 2) throw new TypeError(`Failed to construct 'NavigateEvent': 2 arguments required, but only ${arguments.length} present.`)
    if (typeof init !== 'object' || init === null) throw new TypeError("Failed to construct 'NavigateEvent': The provided value is not of type 'NavigateEventInit'.")
    if (!(init.destination instanceof NavigationDestination)) throw new TypeError("Failed to construct 'NavigateEvent': Failed to read the 'destination' property from 'NavigateEventInit': Required member is undefined.")
    if (!init.signal || typeof (init.signal as { aborted?: unknown }).aborted !== 'boolean') throw new TypeError("Failed to construct 'NavigateEvent': Failed to read the 'signal' property from 'NavigateEventInit': Required member is undefined.")
    super(type, init)
    this.#navigationType = init.navigationType === undefined ? 'push' : enumValue<NavigationType>(init.navigationType, ['push', 'replace', 'reload', 'traverse'], 'navigationType')
    this.#destination = init.destination
    this.#canIntercept = !!init.canIntercept
    this.#userInitiated = !!init.userInitiated
    this.#hashChange = !!init.hashChange
    this.#signal = init.signal
    this.#formData = init.formData ?? null
    this.#downloadRequest = init.downloadRequest === undefined || init.downloadRequest === null ? null : String(init.downloadRequest)
    this.#info = init.info
    this.#hasUAVisualTransition = !!init.hasUAVisualTransition
    this.#sourceElement = init.sourceElement ?? null
  }

  get navigationType(): NavigationType {
    return this.#navigationType
  }
  get destination(): NavigationDestination {
    return this.#destination
  }
  get canIntercept(): boolean {
    return this.#canIntercept
  }
  get userInitiated(): boolean {
    return this.#userInitiated
  }
  get hashChange(): boolean {
    return this.#hashChange
  }
  get signal(): AbortSignal {
    return this.#signal
  }
  get formData(): unknown {
    return this.#formData
  }
  get downloadRequest(): string | null {
    return this.#downloadRequest
  }
  get info(): unknown {
    return this.#info
  }
  get hasUAVisualTransition(): boolean {
    return this.#hasUAVisualTransition
  }
  get sourceElement(): Element | null {
    return this.#sourceElement
  }

  #sharedChecks(method: string): Interceptor {
    const own = interceptors.get(this)
    if (!this.isTrusted || !own) throw new DOMException(`Failed to execute '${method}' on 'NavigateEvent': ${method}() may only be called on a trusted event.`, 'SecurityError')
    if (!own.live) throw new DOMException(`Failed to execute '${method}' on 'NavigateEvent': ${method}() may not be called in a detached window.`, 'InvalidStateError')
    if (this.defaultPrevented) throw new DOMException(`Failed to execute '${method}' on 'NavigateEvent': ${method}() may not be called if the event has been canceled.`, 'InvalidStateError')
    return own
  }

  intercept(options: { handler?: Handler; precommitHandler?: PrecommitHandler; focusReset?: Behavior; scroll?: Behavior } = {}): void {
    const own = this.#sharedChecks('intercept')
    if (!this.#canIntercept) throw new DOMException(`Failed to execute 'intercept' on 'NavigateEvent': A navigation with URL '${this.#destination.url}' cannot be intercepted by in a window with origin '${here().origin}' and URL '${env.url}'.`, 'SecurityError')
    if (!eventDispatching(this)) throw new DOMException("Failed to execute 'intercept' on 'NavigateEvent': intercept() may only be called while the navigate event is being dispatched.", 'InvalidStateError')
    const handler = options?.handler
    const precommit = options?.precommitHandler
    if (handler !== undefined && typeof handler !== 'function') throw new TypeError("Failed to execute 'intercept' on 'NavigateEvent': Failed to read the 'handler' property from 'NavigationInterceptOptions': The provided value is not a function.")
    if (precommit !== undefined && typeof precommit !== 'function') throw new TypeError("Failed to execute 'intercept' on 'NavigateEvent': Failed to read the 'precommitHandler' property from 'NavigationInterceptOptions': The provided value is not a function.")
    const focusReset = options?.focusReset === undefined ? null : enumValue(options.focusReset, ['after-transition', 'manual'], 'focusReset')
    const scroll = options?.scroll === undefined ? null : enumValue(options.scroll, ['after-transition', 'manual'], 'scroll')
    if (precommit) {
      if (!this.cancelable) throw new DOMException("Failed to execute 'intercept' on 'NavigateEvent': Cannot use precommitHandler with a non-cancelable navigation.", 'InvalidStateError')
      own.precommit.push(precommit)
    }
    own.state = 'intercepted'
    if (handler) own.handlers.push(handler)
    if (focusReset) {
      if (own.focusReset && own.focusReset !== focusReset) host.print(1, `The "focusReset" option for NavigateEvent's intercept() was set to "${focusReset}", overriding "${own.focusReset}".`)
      own.focusReset = focusReset
    }
    if (scroll) {
      if (own.scroll && own.scroll !== scroll) host.print(1, `The "scroll" option for NavigateEvent's intercept() was set to "${scroll}", overriding "${own.scroll}".`)
      own.scroll = scroll
    }
  }

  scroll(): void {
    const own = this.#sharedChecks('scroll')
    if (own.state !== 'committed') throw new DOMException("Failed to execute 'scroll' on 'NavigateEvent': scroll() may only be called after the navigation has committed and before it has already scrolled.", 'InvalidStateError')
    processScroll(own)
  }
}
tag(NavigateEvent)

export class NavigationPrecommitController {
  readonly #own: Interceptor

  constructor(token: unknown, own: Interceptor) {
    illegal(token)
    this.#own = own
  }

  redirect(url: string, options: { state?: unknown; info?: unknown; history?: HistoryHandling } = {}): void {
    const own = this.#own
    if (own.state !== 'intercepted' || !own.live) throw new DOMException("Failed to execute 'redirect' on 'NavigationPrecommitController': redirect() may only be called before the navigation commits.", 'InvalidStateError')
    if (own.type !== 'push' && own.type !== 'replace') throw new DOMException(`Failed to execute 'redirect' on 'NavigationPrecommitController': A ${own.type} navigation cannot be redirected.`, 'InvalidStateError')
    let next: URL
    try {
      next = new URL(String(url), env.url)
    } catch {
      throw new DOMException(`Failed to execute 'redirect' on 'NavigationPrecommitController': Invalid URL '${String(url)}'.`, 'SyntaxError')
    }
    if (!canRewrite(next, here())) throw new DOMException(`Failed to execute 'redirect' on 'NavigationPrecommitController': A navigation to '${next.href}' cannot be redirected to in a document with URL '${env.url}'.`, 'SecurityError')
    const history = options?.history === undefined ? 'auto' : enumValue(options.history, ['auto', 'push', 'replace'], 'history')
    if (options && 'state' in options && options.state !== undefined) own.destination.state = serializeForStorage(options.state)
    if (options && 'info' in options && options.info !== undefined) own.info = options.info
    if (history !== 'auto') own.type = history
    own.destination.url = next
  }

  addHandler(handler: Handler): void {
    const own = this.#own
    if (typeof handler !== 'function') throw new TypeError("Failed to execute 'addHandler' on 'NavigationPrecommitController': parameter 1 is not of type 'Function'.")
    if (own.state !== 'intercepted' || !own.live) throw new DOMException("Failed to execute 'addHandler' on 'NavigationPrecommitController': addHandler() may only be called before the navigation commits.", 'InvalidStateError')
    own.handlers.push(handler)
  }
}
tag(NavigationPrecommitController)

export class NavigationCurrentEntryChangeEvent extends Event {
  readonly #navigationType: NavigationType | null
  readonly #from: NavigationHistoryEntry

  constructor(type: string, init: EventInit & { navigationType?: NavigationType | null; from: NavigationHistoryEntry }) {
    if (arguments.length < 2) throw new TypeError(`Failed to construct 'NavigationCurrentEntryChangeEvent': 2 arguments required, but only ${arguments.length} present.`)
    if (!(init?.from instanceof NavigationHistoryEntry)) throw new TypeError("Failed to construct 'NavigationCurrentEntryChangeEvent': Failed to read the 'from' property from 'NavigationCurrentEntryChangeEventInit': Required member is undefined.")
    super(type, init)
    this.#navigationType = init.navigationType === undefined || init.navigationType === null ? null : enumValue<NavigationType>(init.navigationType, ['push', 'replace', 'reload', 'traverse'], 'navigationType')
    this.#from = init.from
  }

  get navigationType(): NavigationType | null {
    return this.#navigationType
  }
  get from(): NavigationHistoryEntry {
    return this.#from
  }
}
tag(NavigationCurrentEntryChangeEvent)

export interface NavigationRequest {
  readonly url: string
  readonly history?: HistoryHandling
  readonly user?: UserInvolvement
  readonly source?: Element | null
  readonly download?: string | null
  readonly state?: Uint8Array | null
  readonly tracker?: Tracker | null
  readonly resource?: PostResource | null
  readonly formData?: object | null
}

let navInit: (navigation: Navigation, type: NavigationType, from: SessionEntry | null) => void
let navList: (navigation: Navigation) => NavigationHistoryEntry[]
let navFire: (navigation: Navigation, request: FireRequest) => 'continue' | 'cancel' | 'handled'
let navUpdated: (navigation: Navigation, replaced: SessionEntry | null, type: NavigationType, dropped?: readonly SessionEntry[]) => void
let navLeave: (navigation: Navigation) => void
let navUpcoming: (navigation: Navigation) => Tracker | null

function finishScroll(own: Interceptor): void {
  if (own.scroll !== 'manual' && own.state === 'committed') processScroll(own)
}

function processScroll(own: Interceptor): void {
  own.state = 'scrolled'
  if (own.type === 'traverse' || own.type === 'reload') {
    const entry = own.destination.entry ? sheOf(own.destination.entry) : current()
    if (entry.scroll) restoreScroll(entry)
    return
  }
  scrollToFragment(own.destination.url.hash)
}

class Navigation extends EventTarget {
  #entries: NavigationHistoryEntry[] = []
  #wrappers = new Map<SessionEntry, NavigationHistoryEntry>()
  #index = -1
  #transition: NavigationTransition | null = null
  #activation: NavigationActivation | null = null
  #ongoing: NavigateEvent | null = null
  #controller: AbortController | null = null
  #tracker: Tracker | null = null
  #upcoming: Tracker | null = null
  #upcomingTraverse = new Map<string, Tracker>()
  #focusAt = -1

  constructor(token: unknown) {
    illegal(token)
    super()
  }

  static {
    navInit = (navigation, type, from) => navigation.#init(type, from)
    navList = (navigation) => navigation.#list()
    navFire = (navigation, request) => navigation.#fire(request)
    navUpdated = (navigation, replaced, type, dropped) => navigation.#updated(replaced, type, dropped)
    navLeave = (navigation) => navigation.#leave()
    navUpcoming = (navigation) => navigation.#upcoming
  }

  #init(type: NavigationType, from: SessionEntry | null): void {
    this.#rebuild()
    const entry = this.currentEntry
    if (!entry || eventsDisabled()) return
    const previous = from && sameOrigin(from.url, env.url) ? this.#wrap(from) : null
    this.#activation = new NavigationActivation(KEY, previous, entry, type)
  }

  #list(): NavigationHistoryEntry[] {
    return eventsDisabled() ? [] : this.#entries
  }

  #wrap(entry: SessionEntry): NavigationHistoryEntry {
    let wrapper = this.#wrappers.get(entry)
    if (!wrapper) {
      wrapper = new NavigationHistoryEntry(KEY, entry)
      this.#wrappers.set(entry, wrapper)
    }
    return wrapper
  }

  #rebuild(): NavigationHistoryEntry[] {
    const list = session.entries
    const at = session.index
    const origin = list[at]!.url
    let start = at
    while (start > 0 && sameOrigin(list[start - 1]!.url, origin)) start--
    let end = at
    while (end < list.length - 1 && sameOrigin(list[end + 1]!.url, origin)) end++
    const kept = list.slice(start, end + 1)
    const removed = this.#entries.filter((e) => !kept.includes(sheOf(e)))
    this.#entries = kept.map((e) => this.#wrap(e))
    this.#index = at - start
    for (const gone of removed) this.#wrappers.delete(sheOf(gone))
    return removed
  }

  entries(): NavigationHistoryEntry[] {
    return [...this.#list()]
  }

  get currentEntry(): NavigationHistoryEntry | null {
    if (eventsDisabled()) return null
    return this.#entries[this.#index] ?? null
  }

  updateCurrentEntry(options: { state: unknown }): void {
    if (typeof options !== 'object' || options === null || !('state' in options)) throw new TypeError("Failed to execute 'updateCurrentEntry' on 'Navigation': Failed to read the 'state' property from 'NavigationUpdateCurrentEntryOptions': Required member is undefined.")
    const entry = this.currentEntry
    if (!entry) throw new DOMException("Failed to execute 'updateCurrentEntry' on 'Navigation': updateCurrentEntry() cannot be called when navigation.currentEntry is null.", 'InvalidStateError')
    const state = serializeForStorage(options.state)
    sheOf(entry).state = state
    fire(this, new NavigationCurrentEntryChangeEvent('currententrychange', { navigationType: null, from: entry }))
  }

  get transition(): NavigationTransition | null {
    return this.#transition
  }

  get activation(): NavigationActivation | null {
    return eventsDisabled() ? null : this.#activation
  }

  get canGoBack(): boolean {
    return !eventsDisabled() && this.#index > 0
  }

  get canGoForward(): boolean {
    return !eventsDisabled() && this.#index >= 0 && this.#index < this.#entries.length - 1
  }

  navigate(url: string, options: { state?: unknown; info?: unknown; history?: HistoryHandling } = {}): NavigationResult {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'navigate' on 'Navigation': 1 argument required, but only 0 present.")
    let next: URL
    try {
      next = new URL(String(url), env.url)
    } catch {
      return earlyError(new DOMException(`Failed to execute 'navigate' on 'Navigation': Invalid URL '${String(url)}'.`, 'SyntaxError'))
    }
    if (next.protocol === 'javascript:') return earlyError(new DOMException("Failed to execute 'navigate' on 'Navigation': A navigation with URL '" + next.href + "' cannot be made with navigation.navigate() because it is a javascript: URL.", 'NotSupportedError'))
    const history = options?.history === undefined ? 'auto' : enumValue(options.history, ['auto', 'push', 'replace'], 'history')
    let state: Uint8Array | null = null
    if (options && options.state !== undefined) {
      try {
        state = serializeForStorage(options.state)
      } catch (error) {
        return earlyError(error)
      }
    }
    if (leaving.value) return earlyError(new DOMException("Failed to execute 'navigate' on 'Navigation': Navigation is not allowed while the document is unloading.", 'InvalidStateError'))
    const tracker = new Tracker(null, options?.info, state)
    this.#upcoming = tracker
    beginNavigation({ url: next.href, history, state, user: 'none' })
    if (this.#upcoming === tracker) {
      this.#upcoming = null
      return earlyError(new DOMException('Navigation was aborted', 'AbortError'))
    }
    return tracker.result()
  }

  reload(options: { state?: unknown; info?: unknown } = {}): NavigationResult {
    let state: Uint8Array | null = current().state
    if (options && options.state !== undefined) {
      try {
        state = serializeForStorage(options.state)
      } catch (error) {
        return earlyError(error)
      }
    }
    if (leaving.value) return earlyError(new DOMException("Failed to execute 'reload' on 'Navigation': Navigation is not allowed while the document is unloading.", 'InvalidStateError'))
    const tracker = new Tracker(null, options?.info, state)
    this.#upcoming = tracker
    reloadDocument({ user: 'none', state })
    if (this.#upcoming === tracker) {
      this.#upcoming = null
      return earlyError(new DOMException('Navigation was aborted', 'AbortError'))
    }
    return tracker.result()
  }

  traverseTo(key: string, options: { info?: unknown } = {}): NavigationResult {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'traverseTo' on 'Navigation': 1 argument required, but only 0 present.")
    const wanted = String(key)
    if (!this.currentEntry) return earlyError(new DOMException("Failed to execute 'traverseTo' on 'Navigation': Invalid state.", 'InvalidStateError'))
    const target = this.#entries.find((e) => e.key === wanted)
    if (!target) return earlyError(new DOMException("Failed to execute 'traverseTo' on 'Navigation': Invalid key", 'InvalidStateError'))
    return this.#traverse(target, options?.info)
  }

  back(options: { info?: unknown } = {}): NavigationResult {
    if (!this.currentEntry || this.#index <= 0) return earlyError(new DOMException("Failed to execute 'back' on 'Navigation': Cannot go back", 'InvalidStateError'))
    return this.#traverse(this.#entries[this.#index - 1]!, options?.info)
  }

  forward(options: { info?: unknown } = {}): NavigationResult {
    if (!this.currentEntry || this.#index >= this.#entries.length - 1) return earlyError(new DOMException("Failed to execute 'forward' on 'Navigation': Cannot go forward", 'InvalidStateError'))
    return this.#traverse(this.#entries[this.#index + 1]!, options?.info)
  }

  #traverse(target: NavigationHistoryEntry, info: unknown): NavigationResult {
    const key = target.key
    const now = this.currentEntry!
    if (key === now.key) {
      const done = Promise.resolve(now)
      return { committed: done, finished: done }
    }
    if (leaving.value) return earlyError(new DOMException('Navigation is not allowed while the document is unloading.', 'InvalidStateError'))
    const existing = this.#upcomingTraverse.get(key)
    if (existing) return existing.result()
    const tracker = new Tracker(key, info, null)
    this.#upcomingTraverse.set(key, tracker)
    traverseTo(session.entries.indexOf(sheOf(target)), 'none')
    return tracker.result()
  }

  #fire(request: FireRequest): 'continue' | 'cancel' | 'handled' {
    if (eventsDisabled()) {
      request.apply?.()
      return request.apply ? 'handled' : 'continue'
    }
    if (this.#ongoing) this.#abort()
    const type = request.type
    let tracker: Tracker | null
    if (type === 'traverse') {
      const key = request.destination.entry?.key ?? ''
      tracker = this.#upcomingTraverse.get(key) ?? null
      this.#upcomingTraverse.delete(key)
    } else {
      tracker = this.#upcoming
      this.#upcoming = null
    }
    this.#tracker = tracker
    const destination = request.destination
    const document = here()
    const canIntercept = canRewrite(destination.url, document) && (request.sameDocument || type !== 'traverse')
    const cancelable = type !== 'traverse' || request.sameDocument
    const hashChange = request.sameDocument && type !== 'reload' && withoutFragment(destination.url) === withoutFragment(document) && fragmentOf(destination.url.href) !== fragmentOf(document.href)
    const controller = new AbortController()
    const own: Interceptor = { state: 'none', handlers: [], precommit: [], focusReset: null, scroll: null, destination, type, info: tracker?.info, live: true }
    const event = new NavigateEvent('navigate', {
      navigationType: type,
      destination: new NavigationDestination(KEY, destination),
      canIntercept,
      userInitiated: request.user !== 'none',
      hashChange,
      signal: controller.signal,
      formData: request.formData ?? null,
      downloadRequest: request.download ?? null,
      info: tracker?.info,
      cancelable,
      sourceElement: request.source ?? null,
    })
    interceptors.set(event, own)
    this.#ongoing = event
    this.#controller = controller
    this.#focusAt = focus.revision
    const proceed = fire(this, event)
    if (!proceed) {
      if (!controller.signal.aborted) this.#abort(event)
      return 'cancel'
    }
    if (this.#ongoing !== event) return own.state === 'none' && !request.sameDocument ? 'continue' : 'cancel'
    const intercepted = own.state !== 'none'
    if (!intercepted && !request.sameDocument) {
      this.#ongoing = null
      this.#controller = null
      this.#tracker = null
      return 'continue'
    }
    const from = this.currentEntry!
    let commit!: () => void
    let failCommit!: (error: unknown) => void
    const committed = new Promise<undefined>((resolve, reject) => {
      commit = () => resolve(undefined)
      failCommit = reject
    })
    committed.catch(() => {})
    let finish!: () => void
    let failFinish!: (error: unknown) => void
    const finished = new Promise<undefined>((resolve, reject) => {
      finish = () => resolve(undefined)
      failFinish = reject
    })
    finished.catch(() => {})
    const transition = intercepted ? new NavigationTransition(KEY, type, from, event.destination, committed, finished) : null
    const run: Run = { event, own, tracker, transition, commit, failCommit, finish, failFinish, committedYet: false, href: destination.url.href }
    this.#runs.set(event, run)
    if (transition) this.#transition = transition
    const go = () => {
      if (controller.signal.aborted) return
      this.#commit(run, request)
      this.#handlers(run)
    }
    if (own.precommit.length) {
      const controllerFor = new NavigationPrecommitController(KEY, own)
      const waiting = own.precommit.map((handler) => {
        try {
          return Promise.resolve(handler.call(undefined, controllerFor))
        } catch (error) {
          return Promise.reject(error)
        }
      })
      Promise.all(waiting).then(go, (error) => this.#failed(run, error))
    } else go()
    return 'handled'
  }

  #runs = new WeakMap<NavigateEvent, Run>()

  #commit(run: Run, request: FireRequest): void {
    const { own } = run
    if (own.state === 'intercepted') own.state = 'committed'
    const destination = own.destination
    if (request.apply && own.type === request.type && destination.url.href === run.href) request.apply()
    else if (own.type === 'push' || own.type === 'replace') commitSameDocument(destination.url.href, own.type, request.classic ?? null, destination.state)
    else if (own.type === 'reload') this.#updated(null, 'reload')
    run.committedYet = true
    run.commit()
  }

  #handlers(run: Run): void {
    const { own, event } = run
    const results = own.handlers.map((handler) => {
      try {
        return Promise.resolve(handler.call(undefined))
      } catch (error) {
        return Promise.reject(error)
      }
    })
    if (!results.length) results.push(Promise.resolve())
    Promise.all(results).then(
      () => {
        if (!own.live || event.signal.aborted) return
        if (this.#ongoing === event) {
          this.#ongoing = null
          this.#controller = null
        }
        this.#finishEvent(own, true)
        const tracker = run.tracker
        if (tracker && this.#tracker === tracker) this.#tracker = null
        tracker?.resolve()
        fire(this, new Event('navigatesuccess'))
        run.finish()
        if (this.#transition === run.transition) this.#transition = null
      },
      (error) => this.#failed(run, error),
    )
  }

  #failed(run: Run, error: unknown): void {
    const { own, event } = run
    if (!own.live || event.signal.aborted) return
    if (this.#ongoing === event) {
      this.#ongoing = null
      this.#controller = null
    }
    this.#finishEvent(own, false)
    fire(this, errorEvent(error))
    const tracker = run.tracker
    if (tracker && this.#tracker === tracker) this.#tracker = null
    tracker?.reject(error)
    if (!run.committedYet) run.failCommit(error)
    run.failFinish(error)
    if (this.#transition === run.transition) this.#transition = null
  }

  #finishEvent(own: Interceptor, fulfilled: boolean): void {
    if (own.state === 'none') return
    if (own.state === 'intercepted' || own.state === 'finished') {
      own.state = 'finished'
      return
    }
    if (own.focusReset !== 'manual' && focus.revision === this.#focusAt) {
      const autofocus = dom.querySelectorAll(documentId, '[autofocus]')[0]
      const element = autofocus === undefined ? null : wrap<Element>(autofocus)
      if (element) (element as unknown as { focus(): void }).focus()
      else if (focusedElement()) setFocus(null)
    }
    if (fulfilled) finishScroll(own)
    own.state = 'finished'
  }

  #abort(event: NavigateEvent | null = this.#ongoing, error: unknown = new DOMException('Navigation was aborted', 'AbortError')): void {
    if (!event) return
    const own = interceptors.get(event)
    const controller = this.#controller
    if (eventDispatching(event)) eventCancel(event)
    if (this.#ongoing === event) {
      this.#ongoing = null
      this.#controller = null
    }
    controller?.abort(error)
    fire(this, errorEvent(error))
    const run = this.#runs.get(event)
    const tracker = run?.tracker ?? (this.#tracker && !run ? this.#tracker : null)
    if (tracker) {
      if (this.#tracker === tracker) this.#tracker = null
      tracker.reject(error)
    }
    if (run) {
      if (!run.committedYet) run.failCommit(error)
      run.failFinish(error)
      if (this.#transition === run.transition) this.#transition = null
    }
    if (own) own.live = false
  }

  #updated(replaced: SessionEntry | null, type: NavigationType, dropped: readonly SessionEntry[] = []): void {
    if (eventsDisabled()) return
    const from = replaced ? this.#wrap(replaced) : this.currentEntry
    const removed = this.#rebuild()
    const disposed = [...removed, ...dropped.map((e) => this.#wrappers.get(e) ?? new NavigationHistoryEntry(KEY, e))]
    const now = this.currentEntry!
    if (this.#tracker) {
      this.#tracker.commitTo(now)
    }
    if (from) fire(this, new NavigationCurrentEntryChangeEvent('currententrychange', { navigationType: type, from }))
    for (const gone of new Set(disposed)) if (gone !== now) fire(gone, new Event('dispose'))
  }

  #leave(): void {
    if (this.#ongoing) this.#abort()
  }

}
defineHandlers(Navigation.prototype, ['navigate', 'navigatesuccess', 'navigateerror', 'currententrychange'])
tag(Navigation)
export { Navigation }

interface Run {
  readonly event: NavigateEvent
  readonly own: Interceptor
  readonly tracker: Tracker | null
  readonly transition: NavigationTransition | null
  readonly commit: () => void
  readonly failCommit: (error: unknown) => void
  readonly finish: () => void
  readonly failFinish: (error: unknown) => void
  committedYet: boolean
  readonly href: string
}

interface FireRequest {
  readonly type: NavigationType
  readonly destination: Destination
  readonly sameDocument: boolean
  readonly user: UserInvolvement
  readonly source?: Element | null
  readonly download?: string | null
  readonly classic?: Uint8Array | null
  readonly apply?: () => void
  readonly formData?: object | null
}


function errorEvent(error: unknown): ErrorEvent {
  const e = error as { message?: unknown } | null
  const message = typeof e === 'object' && e !== null && typeof e.message === 'string' ? e.message : String(error)
  return new ErrorEvent('navigateerror', { error, message })
}

export const navigation = new Navigation(KEY)

export const leaving = { value: false }

function fires(url: URL): boolean {
  if (['http:', 'https:', 'about:', 'blob:', 'data:', 'file:'].includes(url.protocol)) return true
  return appSchemes.standard(url.protocol)
}

function rewritable(href: string): boolean {
  let url: URL
  try {
    url = new URL(href)
  } catch {
    return false
  }
  if (canRewrite(url, here())) return true
  host.print(1, `acde-dom: a same-document navigation to ${href.slice(0, 120)} is not this document's; refused`)
  return false
}

function commitSameDocument(href: string, type: 'push' | 'replace', classic: Uint8Array | null, state: Uint8Array | null): void {
  if (!rewritable(href)) return
  const old = current()
  keepScroll(old)
  const entry = new SessionEntry(href, type === 'replace' ? old.key : host.randomUUID(), documentKey(), classic, state)
  entry.resource = old.resource
  let dropped: SessionEntry[] = []
  if (type === 'push') {
    dropped = session.entries.splice(session.index + 1)
    session.entries.push(entry)
    session.index = session.entries.length - 1
  } else session.entries[session.index] = entry
  env.url = href
  navUpdated(navigation, type === 'replace' ? old : null, type, dropped)
}

export function updateHistory(href: string, type: 'push' | 'replace', classic: Uint8Array | null): boolean {
  const url = new URL(href)
  const step = navFire(navigation, {
    type,
    destination: { url, entry: null, state: null, sameDocument: true },
    sameDocument: true,
    user: 'none',
    classic,
    apply: () => commitSameDocument(href, type, classic, null),
  })
  return step !== 'cancel'
}

function fragment(url: URL, type: 'push' | 'replace', request: NavigationRequest): void {
  const oldURL = env.url
  const apply = () => {
    commitSameDocument(url.href, type, null, request.state ?? null)
    scrollToFragment(url.hash)
    if (fragmentOf(oldURL) === fragmentOf(url.href)) return
    host.setTimer(0, () => {
      fire(G as unknown as EventTarget, new HashChangeEvent('hashchange', { oldURL, newURL: url.href }))
    })
  }
  if (request.user === 'browser UI') return apply()
  navFire(navigation, { type, destination: { url, entry: null, state: request.state ?? null, sameDocument: true }, sameDocument: true, user: request.user ?? 'none', source: request.source ?? null, apply })
}

export function beginNavigation(request: NavigationRequest): void {
  const url = new URL(request.url, env.url)
  const now = here()
  const user = request.user ?? 'none'
  let type: 'push' | 'replace'
  if ((request.history ?? 'auto') === 'auto') type = url.href === now.href && (user === 'browser UI' || url.origin === now.origin) ? 'replace' : 'push'
  else type = request.history as 'push' | 'replace'
  const resource = request.resource ?? null
  const sameDoc = url.hash !== '' || url.href.endsWith('#')
  if (!resource && sameDoc && withoutFragment(url) === withoutFragment(now)) return fragment(url, type, request)
  if (user !== 'browser UI' && sameOrigin(url.href, now.href) && fires(url)) {
    const destination = { url, entry: null, state: request.state ?? null, sameDocument: false }
    const step = navFire(navigation, { type, destination, sameDocument: false, user, source: request.source ?? null, download: request.download ?? null, formData: request.formData ?? null })
    if (step !== 'continue') return
  }
  leaveFor(url.href, type, request.state ?? null, resource)
}

function leaveFor(href: string, type: 'push' | 'replace', state: Uint8Array | null, resource: PostResource | null): void {
  const old = current()
  keepScroll(old)
  let entries: SessionEntry[]
  let index: number
  const fresh = new SessionEntry(href, type === 'replace' ? old.key : host.randomUUID(), '', null, state)
  fresh.resource = resource
  if (type === 'push') {
    entries = [...session.entries.slice(0, session.index + 1), fresh]
    index = entries.length - 1
  } else {
    entries = [...session.entries]
    entries[session.index] = fresh
    index = session.index
  }
  env.navigate(href, '_self', handoff(entries, index, type, old))
}

export function reloadDocument(request: { user: UserInvolvement; state?: Uint8Array | null }): void {
  const now = here()
  if (request.user !== 'browser UI') {
    const step = navFire(navigation, { type: 'reload', destination: { url: now, entry: null, state: request.state ?? current().state, sameDocument: false }, sameDocument: false, user: request.user })
    if (step !== 'continue') return
  }
  const old = current()
  keepScroll(old)
  const entries = [...session.entries]
  const again = new SessionEntry(old.url, old.key, '', old.classic, request.state === undefined ? old.state : request.state, old.id)
  again.scroll = old.scroll
  again.resource = old.resource
  entries[session.index] = again
  env.reload(handoff(entries, session.index, 'reload', old))
}

export function traverseTo(target: number, user: UserInvolvement): void {
  const entry = session.entries[target]
  if (!entry || target === session.index) return
  host.setTimer(0, () => {
    if (session.entries[target] !== entry) return
    const sameDocument = entry.doc === documentKey()
    const wrapper = navigation.entries().find((e) => sheOf(e) === entry) ?? null
    const url = new URL(entry.url)
    if (sameDocument) {
      const apply = () => applyTraversal(target)
      if (user === 'browser UI') return apply()
      navFire(navigation, { type: 'traverse', destination: { url, entry: wrapper, state: entry.state, sameDocument: true }, sameDocument: true, user, apply })
      return
    }
    if (user !== 'browser UI' && wrapper) {
      const step = navFire(navigation, { type: 'traverse', destination: { url, entry: wrapper, state: entry.state, sameDocument: false }, sameDocument: false, user })
      if (step === 'cancel') return
    }
    const old = current()
    keepScroll(old)
    env.navigate(entry.url, '_self', handoff(session.entries, target, 'traverse', old))
  })
}

function applyTraversal(target: number): void {
  const entry = session.entries[target]!
  if (!rewritable(entry.url)) return
  const old = current()
  keepScroll(old)
  const oldURL = env.url
  session.index = target
  env.url = entry.url
  navUpdated(navigation, null, 'traverse')
  fire(G as unknown as EventTarget, new PopStateEvent('popstate', { state: historyState.state }))
  const before = new URL(oldURL)
  const after = new URL(entry.url)
  if (before.hash !== after.hash) {
    if (entry.classic === null && !entry.scroll) scrollToFragment(after.hash)
    host.setTimer(0, () => fire(G as unknown as EventTarget, new HashChangeEvent('hashchange', { oldURL, newURL: entry.url })))
  }
  if (entry.scroll) restoreScroll(entry)
}

export function traverseBy(delta: number, user: UserInvolvement): void {
  traverseTo(session.index + delta, user)
}

export function navigationLeaving(): void {
  leaving.value = true
  navLeave(navigation)
}

export function navigationStays(): void {
  leaving.value = false
}

export function documentResource(): PostResource | null {
  return current().resource
}

export function dropDocumentResource(): void {
  current().resource = null
}

export function upcomingTracker(): unknown {
  return navUpcoming(navigation)
}
