import { EventTarget } from './event'
import { DOMException } from './exception'
import { host, tag } from './host'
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

export class Performance extends EventTarget {
  #entries: PerformanceEntry[] = []
  readonly #window: boolean

  constructor(window = false) {
    super()
    this.#window = window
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
      const why = "either the event hasn't happened yet, or it would provide cross-origin timing information."
      throw new DOMException(`${MEASURE}'${name}' is empty: ${why}`, 'InvalidAccessError')
    }
    const mark = this.#entries.findLast((e) => e.name === name && e.entryType === 'mark')
    if (!mark) throw new DOMException(`${MEASURE}The mark '${name}' does not exist.`, 'SyntaxError')
    return mark.startTime
  }

  #add(entry: PerformanceEntry): void {
    this.#entries.push(entry)
    if (this.#entries.length > 2 * MAX) this.#entries = this.#entries.slice(-MAX)
  }

  getEntries(): PerformanceEntry[] {
    return this.#entries.slice()
  }

  getEntriesByType(type: string): PerformanceEntry[] {
    return this.#entries.filter((e) => e.entryType === type)
  }

  getEntriesByName(name: string, type?: string): PerformanceEntry[] {
    return this.#entries.filter((e) => e.name === name && (type === undefined || e.entryType === type))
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
    return { timeOrigin: this.timeOrigin }
  }
}
tag(Performance)
