import { host } from '../core/host'
import type { AudioNative } from '../native'
import type { BaseAudioContext } from './context'
import type { AudioScheduledSourceNode } from './nodes'

export let native: AudioNative | null = null
let nextId = 1
export const newId = (): number => nextId++

export function setNative(audio: AudioNative): void {
  native = audio
}

export function audioNative(): AudioNative | null {
  return native
}

export const mediaEvents = { ended: (_media: number): void => {} }

export const ID = Symbol('id')
export const CONTEXT = Symbol('context')
export const CURVED = Symbol('curved')
export const UPLOAD = Symbol('upload')
export const SET_STATE = Symbol('setState')

export interface ParamOwner {
  readonly [ID]: number
  readonly [CONTEXT]: BaseAudioContext
}

export const playing = new Map<number, AudioScheduledSourceNode>()
export const releasedNodes = new FinalizationRegistry<number>((id) => native?.release(id))
export const releasedBuffers = new FinalizationRegistry<number>((id) => native?.releaseBuffer(id))
export const releasedWaves = new FinalizationRegistry<number>((id) => native?.releasePeriodicWave(id))
export const warned = new Set<string>()

export function finite(what: string, value: unknown): number {
  const n = Number(value)
  if (!Number.isFinite(n)) throw new TypeError(`Failed to execute '${what}': the value provided is non-finite.`)
  return n
}

export function time(what: string, value: unknown): number {
  const t = finite(what, value)
  if (t < 0) throw new RangeError(`Failed to execute '${what}': the time must be non-negative.`)
  return t
}

export function warnOnce(what: string, message: string): void {
  if (warned.has(what)) return
  warned.add(what)
  host.print(1, `acde-dom: ${message}`)
}
