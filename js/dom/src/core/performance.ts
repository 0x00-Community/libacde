import { EventTarget } from './event'
import { DOMException } from './exception'
import { constants, guarded, host, queueTask, tag } from './host'
import { now as clockNow } from './clock'

export class PerformanceEntry {
  constructor(
    readonly name: string,
    readonly entryType: string,
    readonly startTime: number,
    readonly duration: number,
    readonly detail: unknown = null,
  ) {}

  toJSON(): object {
    return { name: this.name, entryType: this.entryType, startTime: this.startTime, duration: this.duration }
  }
}
tag(PerformanceEntry)

export class PerformanceMark extends PerformanceEntry {}
tag(PerformanceMark)
export class PerformanceMeasure extends PerformanceEntry {}
tag(PerformanceMeasure)
export class PerformancePaintTiming extends PerformanceEntry {}
tag(PerformancePaintTiming)

export type NavigationType = 'navigate' | 'reload' | 'back_forward' | 'prerender'

/** The points of a page load, in ms since the time origin (0: not reached yet). */
export interface NavigationTimes {
  responseEnd: number
  domInteractive: number
  domContentLoadedEventStart: number
  domContentLoadedEventEnd: number
  domComplete: number
  loadEventStart: number
  loadEventEnd: number
}

const NAVIGATION_FIELDS = [
  'initiatorType', 'deliveryType', 'nextHopProtocol', 'workerStart', 'redirectStart', 'redirectEnd', 'fetchStart', 'domainLookupStart',
  'domainLookupEnd', 'connectStart', 'connectEnd', 'secureConnectionStart', 'requestStart', 'responseStart', 'responseEnd', 'transferSize',
  'encodedBodySize', 'decodedBodySize', 'responseStatus', 'serverTiming', 'unloadEventStart', 'unloadEventEnd', 'domInteractive',
  'domContentLoadedEventStart', 'domContentLoadedEventEnd', 'domComplete', 'loadEventStart', 'loadEventEnd', 'type', 'redirectCount',
  'activationStart', 'criticalCHRestart',
] as const

/** The document's load as one entry; the page fills `times` in as the load goes. */
export class PerformanceNavigationTiming extends PerformanceEntry {
  readonly #times: NavigationTimes
  readonly #type: NavigationType

  constructor(url: string, times: NavigationTimes, type: NavigationType) {
    super(url, 'navigation', 0, 0)
    this.#times = times
    this.#type = type
    Object.defineProperty(this, 'duration', { get: () => this.#times.loadEventEnd, enumerable: true, configurable: true })
  }

  get initiatorType(): string { return 'navigation' }
  get deliveryType(): string { return '' }
  get nextHopProtocol(): string { return '' }
  get workerStart(): number { return 0 }
  get redirectStart(): number { return 0 }
  get redirectEnd(): number { return 0 }
  get fetchStart(): number { return 0 }
  get domainLookupStart(): number { return 0 }
  get domainLookupEnd(): number { return 0 }
  get connectStart(): number { return 0 }
  get connectEnd(): number { return 0 }
  get secureConnectionStart(): number { return 0 }
  get requestStart(): number { return 0 }
  get responseStart(): number { return this.#times.responseEnd }
  get responseEnd(): number { return this.#times.responseEnd }
  get transferSize(): number { return 0 }
  get encodedBodySize(): number { return 0 }
  get decodedBodySize(): number { return 0 }
  get responseStatus(): number { return 200 }
  get serverTiming(): readonly unknown[] { return [] }
  get unloadEventStart(): number { return 0 }
  get unloadEventEnd(): number { return 0 }
  get domInteractive(): number { return this.#times.domInteractive }
  get domContentLoadedEventStart(): number { return this.#times.domContentLoadedEventStart }
  get domContentLoadedEventEnd(): number { return this.#times.domContentLoadedEventEnd }
  get domComplete(): number { return this.#times.domComplete }
  get loadEventStart(): number { return this.#times.loadEventStart }
  get loadEventEnd(): number { return this.#times.loadEventEnd }
  get type(): NavigationType { return this.#type }
  get redirectCount(): number { return 0 }
  get activationStart(): number { return 0 }
  get criticalCHRestart(): number { return 0 }

  override toJSON(): object {
    const json: Record<string, unknown> = { ...super.toJSON(), duration: this.duration }
    for (const field of NAVIGATION_FIELDS) json[field] = this[field]
    return json
  }
}
tag(PerformanceNavigationTiming)

const SUPPORTED = Object.freeze(['mark', 'measure', 'navigation', 'paint'])
const SUPPORTED_OFF_WINDOW = Object.freeze(['mark', 'measure'])

/** The entries a PerformanceObserver callback gets. */
export class PerformanceObserverEntryList {
  readonly #entries: readonly PerformanceEntry[]

  constructor(entries: readonly PerformanceEntry[]) {
    this.#entries = entries
  }

  getEntries(): PerformanceEntry[] {
    return byStart(this.#entries)
  }

  getEntriesByType(type: string): PerformanceEntry[] {
    return byStart(this.#entries.filter((e) => e.entryType === String(type)))
  }

  getEntriesByName(name: string, type?: string): PerformanceEntry[] {
    return byStart(this.#entries.filter((e) => e.name === String(name) && (type === undefined || e.entryType === String(type))))
  }
}
tag(PerformanceObserverEntryList)

type ObserverCallback = (entries: PerformanceObserverEntryList, observer: PerformanceObserver, options?: { droppedEntriesCount: number }) => void

interface ObserveOptions { entryTypes?: readonly string[]; type?: string; buffered?: boolean }

const OBSERVE = "Failed to execute 'observe' on 'PerformanceObserver': "

let offer: (observer: PerformanceObserver, entry: PerformanceEntry) => boolean
let deliver: (observer: PerformanceObserver) => void
let registered: PerformanceObserver[] = []
let queued = false
let timeline: Performance | null = null

export class PerformanceObserver {
  readonly #callback: ObserverCallback
  #buffer: PerformanceEntry[] = []
  #types = new Set<string>()
  #mode: 'multiple' | 'single' | null = null

  constructor(callback: ObserverCallback) {
    if (typeof callback !== 'function') {
      throw new TypeError("Failed to construct 'PerformanceObserver': The callback provided as parameter 1 is not a function.")
    }
    this.#callback = callback
  }

  static get supportedEntryTypes(): readonly string[] {
    return supported()
  }

  observe(options: ObserveOptions = {}): void {
    const { entryTypes, type } = options
    if (entryTypes === undefined && type === undefined) throw new TypeError(`${OBSERVE}An observe() call must include either entryTypes or type arguments.`)
    if (entryTypes !== undefined && (type !== undefined || options.buffered !== undefined)) {
      throw new TypeError(`${OBSERVE}An observe() call must not include both entryTypes and type arguments.`)
    }
    const mode = entryTypes !== undefined ? 'multiple' : 'single'
    if (this.#mode !== null && this.#mode !== mode) {
      const was = this.#mode === 'multiple' ? 'entryTypes' : 'type'
      throw new DOMException(`${OBSERVE}This observer has performed observe({${was}:...}, therefore it cannot perform observe({${mode === 'multiple' ? 'entryTypes' : 'type'}:...})`, 'InvalidModificationError')
    }
    if (mode === 'multiple') {
      const wanted = [...entryTypes!].map(String).filter((t) => supported().includes(t))
      if (wanted.length === 0) return
      this.#mode = 'multiple'
      this.#types = new Set(wanted)
    } else {
      const wanted = String(type)
      if (!supported().includes(wanted)) return
      this.#mode = 'single'
      this.#types.add(wanted)
      if (options.buffered && timeline) {
        const earlier = timeline.getEntriesByType(wanted)
        if (earlier.length) {
          this.#buffer.push(...earlier)
          schedule()
        }
      }
    }
    if (!registered.includes(this)) registered.push(this)
  }

  disconnect(): void {
    registered = registered.filter((o) => o !== this)
    this.#buffer = []
    this.#types.clear()
    this.#mode = null
  }

  takeRecords(): PerformanceEntry[] {
    const records = this.#buffer
    this.#buffer = []
    return records
  }

  static {
    offer = (observer, entry) => {
      if (!observer.#types.has(entry.entryType)) return false
      observer.#buffer.push(entry)
      return true
    }
    deliver = (observer) => {
      if (observer.#buffer.length === 0) return
      const entries = new PerformanceObserverEntryList(observer.takeRecords())
      guarded(() => observer.#callback.call(observer, entries, observer, { droppedEntriesCount: 0 }))
    }
  }
}
tag(PerformanceObserver)


function schedule(): void {
  if (queued) return
  queued = true
  queueTask(() => {
    queued = false
    for (const observer of [...registered]) deliver(observer)
  })
}

function queueEntry(entry: PerformanceEntry): void {
  let any = false
  for (const observer of registered) any = offer(observer, entry) || any
  if (any) schedule()
}

function supported(): readonly string[] {
  return timeline?.[WINDOW] ? SUPPORTED : SUPPORTED_OFF_WINDOW
}

function byStart(entries: readonly PerformanceEntry[]): PerformanceEntry[] {
  return [...entries].sort((a, b) => a.startTime - b.startTime)
}

/** The legacy `performance.timing`: the load's points as epoch milliseconds (0: not reached). */
export class PerformanceTiming {
  readonly #navigation: () => PerformanceNavigationTiming | null
  readonly #origin: () => number

  constructor(navigation: () => PerformanceNavigationTiming | null, origin: () => number) {
    this.#navigation = navigation
    this.#origin = origin
  }

  #at(field: keyof NavigationTimes | 'start' | 'fetchStart'): number {
    const origin = Math.round(this.#origin())
    if (field === 'start' || field === 'fetchStart') return origin
    const n = this.#navigation()
    const value = n ? n[field] : 0
    return value > 0 ? Math.round(this.#origin() + value) : 0
  }

  get navigationStart(): number { return this.#at('start') }
  get unloadEventStart(): number { return 0 }
  get unloadEventEnd(): number { return 0 }
  get redirectStart(): number { return 0 }
  get redirectEnd(): number { return 0 }
  get fetchStart(): number { return this.#at('fetchStart') }
  get domainLookupStart(): number { return this.#at('fetchStart') }
  get domainLookupEnd(): number { return this.#at('fetchStart') }
  get connectStart(): number { return this.#at('fetchStart') }
  get connectEnd(): number { return this.#at('fetchStart') }
  get secureConnectionStart(): number { return 0 }
  get requestStart(): number { return this.#at('fetchStart') }
  get responseStart(): number { return this.#at('responseEnd') }
  get responseEnd(): number { return this.#at('responseEnd') }
  get domLoading(): number { return this.#at('responseEnd') }
  get domInteractive(): number { return this.#at('domInteractive') }
  get domContentLoadedEventStart(): number { return this.#at('domContentLoadedEventStart') }
  get domContentLoadedEventEnd(): number { return this.#at('domContentLoadedEventEnd') }
  get domComplete(): number { return this.#at('domComplete') }
  get loadEventStart(): number { return this.#at('loadEventStart') }
  get loadEventEnd(): number { return this.#at('loadEventEnd') }

  toJSON(): object {
    const json: Record<string, number> = {}
    for (const name of LEGACY) json[name] = this[name]
    return json
  }
}
tag(PerformanceTiming)

const LEGACY = [
  'navigationStart', 'unloadEventStart', 'unloadEventEnd', 'redirectStart', 'redirectEnd', 'fetchStart', 'domainLookupStart', 'domainLookupEnd',
  'connectStart', 'connectEnd', 'secureConnectionStart', 'requestStart', 'responseStart', 'responseEnd', 'domLoading', 'domInteractive',
  'domContentLoadedEventStart', 'domContentLoadedEventEnd', 'domComplete', 'loadEventStart', 'loadEventEnd',
] as const

/** The legacy `performance.navigation`. */
export class PerformanceNavigation {
  readonly #navigation: () => PerformanceNavigationTiming | null

  constructor(navigation: () => PerformanceNavigationTiming | null) {
    this.#navigation = navigation
  }

  get type(): number {
    const type = this.#navigation()?.type
    return type === 'reload' ? 1 : type === 'back_forward' ? 2 : 0
  }

  get redirectCount(): number {
    return 0
  }

  toJSON(): object {
    return { type: this.type, redirectCount: this.redirectCount }
  }
}
constants(PerformanceNavigation, { TYPE_NAVIGATE: 0, TYPE_RELOAD: 1, TYPE_BACK_FORWARD: 2, TYPE_RESERVED: 255 })
tag(PerformanceNavigation)

/** What the page tells its window's Performance (not part of the web API). */
export const PERFORMANCE_INTERNALS = Symbol('performance internals')

export interface PerformanceInternals {
  navigation(url: string, type: NavigationType): NavigationTimes
  paint(name: 'first-paint' | 'first-contentful-paint', time: number): void
  painted(name: 'first-paint' | 'first-contentful-paint'): boolean
}

const MAX = 1000

type MeasureOptions = { start?: number | string; end?: number | string; duration?: number; detail?: unknown }

const MEASURE_FIELDS = ['start', 'end', 'duration', 'detail'] as const

const MARK = "Failed to execute 'mark' on 'Performance': "
const MEASURE = "Failed to execute 'measure' on 'Performance': "
const NON_EMPTY = `${MEASURE}If a non-empty PerformanceMeasureOptions object was passed, `

function measureOptions(startOrOptions: string | MeasureOptions | undefined, endMark: string | undefined): MeasureOptions | null {
  const options = typeof startOrOptions === 'object' && startOrOptions !== null ? startOrOptions : null
  if (!options || !MEASURE_FIELDS.some((field) => options[field] !== undefined)) return null
  if (endMark !== undefined) throw new TypeError(`${NON_EMPTY}|end_mark| must not be passed.`)
  if (options.start === undefined && options.end === undefined) {
    throw new TypeError(`${NON_EMPTY}at least one of its 'start' or 'end' properties must be present.`)
  }
  if (options.start !== undefined && options.end !== undefined && options.duration !== undefined) {
    throw new TypeError(`${NON_EMPTY}it must not have all of its 'start', 'duration', and 'end' properties defined`)
  }
  return options
}

const TIMING = new Set([
  'navigationStart', 'unloadEventStart', 'unloadEventEnd', 'redirectStart', 'redirectEnd', 'fetchStart', 'domainLookupStart', 'domainLookupEnd',
  'connectStart', 'connectEnd', 'secureConnectionStart', 'requestStart', 'responseStart', 'responseEnd', 'domLoading', 'domInteractive',
  'domContentLoadedEventStart', 'domContentLoadedEventEnd', 'domComplete', 'loadEventStart', 'loadEventEnd',
])

const WINDOW = Symbol('window')

export class Performance extends EventTarget {
  #entries: PerformanceEntry[] = []
  readonly #window: boolean

  #navigation: PerformanceNavigationTiming | null = null
  #paints = new Set<string>()
  #timing: PerformanceTiming | null = null
  #legacy: PerformanceNavigation | null = null

  constructor(window = false) {
    super()
    this.#window = window
    timeline = this
  }

  get [WINDOW](): boolean {
    return this.#window
  }

  get timing(): PerformanceTiming | undefined {
    if (!this.#window) return undefined
    return (this.#timing ??= new PerformanceTiming(() => this.#navigation, () => this.timeOrigin))
  }

  get navigation(): PerformanceNavigation | undefined {
    if (!this.#window) return undefined
    return (this.#legacy ??= new PerformanceNavigation(() => this.#navigation))
  }

  get [PERFORMANCE_INTERNALS](): PerformanceInternals {
    return {
      navigation: (url, type) => {
        const times: NavigationTimes = {
          responseEnd: 0, domInteractive: 0, domContentLoadedEventStart: 0, domContentLoadedEventEnd: 0, domComplete: 0, loadEventStart: 0, loadEventEnd: 0,
        }
        this.#navigation = new PerformanceNavigationTiming(url, times, type)
        this.#entries = this.#entries.filter((e) => e.entryType !== 'navigation')
        this.#add(this.#navigation)
        return times
      },
      paint: (name, time) => {
        if (this.#paints.has(name)) return
        this.#paints.add(name)
        this.#add(new PerformancePaintTiming(name, 'paint', time, 0))
      },
      painted: (name) => this.#paints.has(name),
    }
  }

  now(): number {
    return clockNow()
  }

  get timeOrigin(): number {
    return host.timeOrigin()
  }

  mark(name: string, options?: { startTime?: number; detail?: unknown }): PerformanceMark {
    const text = String(name)
    if (this.#window && TIMING.has(text)) {
      throw new DOMException(`${MARK}'${text}' is part of the PerformanceTiming interface, and cannot be used as a mark name.`, 'SyntaxError')
    }
    const startTime = options?.startTime ?? clockNow()
    if (startTime < 0) throw new TypeError(`${MARK}'${text}' cannot have a negative start time.`)
    const entry = new PerformanceMark(text, 'mark', startTime, 0, options?.detail ?? null)
    this.#add(entry)
    return entry
  }

  measure(name: string, startOrOptions?: string | MeasureOptions, endMark?: string): PerformanceMeasure {
    const given = measureOptions(startOrOptions, endMark)
    const end = this.#end(given, endMark)
    let start: number
    if (given?.start !== undefined) start = this.#timestamp(given.start)
    else if (given?.duration !== undefined && given.end !== undefined) start = end - this.#timestamp(given.duration)
    else if (typeof startOrOptions === 'string') start = this.#timestamp(startOrOptions)
    else start = 0
    const entry = new PerformanceMeasure(String(name), 'measure', start, end - start, given?.detail ?? null)
    this.#add(entry)
    return entry
  }

  #end(given: MeasureOptions | null, endMark: string | undefined): number {
    if (endMark !== undefined) return this.#timestamp(endMark)
    if (given?.end !== undefined) return this.#timestamp(given.end)
    if (given?.start !== undefined && given.duration !== undefined) return this.#timestamp(given.start) + this.#timestamp(given.duration)
    return clockNow()
  }

  #timestamp(at: number | string): number {
    if (typeof at === 'number') {
      if (at < 0) throw new TypeError(`${MEASURE}'${at}' is a negative time.`)
      return at
    }
    const name = String(at)
    if (this.#window && TIMING.has(name)) {
      if (name === 'navigationStart') return 0
      const reached = this.#navigation && name in this.#navigation ? (this.#navigation as unknown as Record<string, number>)[name] : 0
      if (typeof reached === 'number' && reached > 0) return reached
      const why = "either the event hasn't happened yet, or it would provide cross-origin timing information."
      throw new DOMException(`${MEASURE}'${name}' is empty: ${why}`, 'InvalidAccessError')
    }
    const mark = this.#entries.findLast((e) => e.name === name && e.entryType === 'mark')
    if (!mark) throw new DOMException(`${MEASURE}The mark '${name}' does not exist.`, 'SyntaxError')
    return mark.startTime
  }

  #add(entry: PerformanceEntry): void {
    this.#entries.push(entry)
    if (this.#entries.length > 2 * MAX) {
      const kept = this.#entries.filter((e) => e.entryType === 'navigation' || e.entryType === 'paint')
      this.#entries = [...kept, ...this.#entries.filter((e) => !kept.includes(e)).slice(-MAX)]
    }
    queueEntry(entry)
  }

  getEntries(): PerformanceEntry[] {
    return byStart(this.#entries)
  }

  getEntriesByType(type: string): PerformanceEntry[] {
    return byStart(this.#entries.filter((e) => e.entryType === String(type)))
  }

  getEntriesByName(name: string, type?: string): PerformanceEntry[] {
    return byStart(this.#entries.filter((e) => e.name === String(name) && (type === undefined || e.entryType === String(type))))
  }

  clearMarks(name?: string): void {
    this.#entries = this.#entries.filter((e) => e.entryType !== 'mark' || (name !== undefined && e.name !== name))
  }

  clearMeasures(name?: string): void {
    this.#entries = this.#entries.filter((e) => e.entryType !== 'measure' || (name !== undefined && e.name !== name))
  }

  clearResourceTimings(): void {}
  setResourceTimingBufferSize(): void {}

  toJSON(): object {
    if (!this.#window) return { timeOrigin: this.timeOrigin }
    return { timeOrigin: this.timeOrigin, timing: this.timing!.toJSON(), navigation: this.navigation!.toJSON() }
  }
}
tag(Performance)
