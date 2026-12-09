import type { HostNative } from '../native'
import { AbortController, AbortSignal } from './abort'
import { Blob, File, FileReader } from './blob'
import { installClone } from './clone'
import { createConsole } from './console'
import { Crypto, CryptoKey, SubtleCrypto } from './crypto'
import { atob, btoa, TextDecoder, TextEncoder } from './encoding'
import { CloseEvent, CustomEvent, ErrorEvent, Event, EventTarget, MessageEvent, ProgressEvent, PromiseRejectionEvent } from './event'
import { DOMException, QuotaExceededError } from './exception'
import { bindHost, globalMembers, globals, KEY, report } from './host'
import { BroadcastChannel, MessageChannel, MessagePort, structuredClone } from './message'
import {
  Performance, PerformanceEntry, PerformanceMark, PerformanceMeasure, PerformanceNavigation, PerformanceNavigationTiming, PerformanceObserver,
  PerformanceObserverEntryList, PerformancePaintTiming, PerformanceTiming,
} from './performance'
import { timerGlobals } from './timers'
import { URL, URLSearchParams } from './url'

export interface CoreOptions {
  readonly nodeTimers?: boolean
  readonly window?: boolean
}

export function installCore(global: typeof globalThis, native: HostNative, options: CoreOptions = {}): void {
  bindHost(global, native)
  installClone()
  globalMembers(global, {
    performance: new Performance(!!options.window), crypto: new Crypto(KEY),
    ...timerGlobals(!!options.nodeTimers),
    structuredClone,
    reportError: (error: unknown) => report(error),
    atob, btoa,
  })
  globals(global, {
    console: createConsole(),
    URL, URLSearchParams, TextEncoder, TextDecoder,
    Crypto, CryptoKey, SubtleCrypto, Performance, PerformanceEntry, PerformanceMark, PerformanceMeasure, PerformanceObserver, PerformanceObserverEntryList,
    ...(options.window ? { PerformancePaintTiming, PerformanceNavigationTiming, PerformanceTiming, PerformanceNavigation } : {}),
    AbortController, AbortSignal,
    Event, EventTarget, CustomEvent, ErrorEvent, MessageEvent, ProgressEvent, CloseEvent, PromiseRejectionEvent,
    DOMException, QuotaExceededError,
    Blob, File, FileReader,
    MessageChannel, MessagePort, BroadcastChannel,
  })
}
