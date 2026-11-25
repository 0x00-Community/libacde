import { DOMException } from '../core/exception'
import { illegal, tag } from '../core/host'
import type { BaseAudioContext } from './context'
import { CONTEXT, CURVED, finite, ID, native, type ParamOwner, time } from './shared'

export class AudioParam {
  readonly #owner: ParamOwner
  readonly #node: number
  readonly #index: number
  readonly #default: number
  readonly #min: number
  readonly #max: number
  #value: number
  #automated = false
  #curve: [start: number, end: number] | null = null

  constructor(token: unknown, owner: ParamOwner, index: number, defaultValue: number, min: number, max: number) {
    illegal(token)
    this.#owner = owner
    this.#node = owner[ID]
    this.#index = index
    this.#default = Math.fround(defaultValue)
    this.#min = Math.fround(min)
    this.#max = Math.fround(max)
    this.#value = this.#default
  }

  get defaultValue(): number {
    return this.#default
  }
  get minValue(): number {
    return this.#min
  }
  get maxValue(): number {
    return this.#max
  }
  get automationRate(): string {
    return 'a-rate'
  }
  set automationRate(_value: string) {}

  get value(): number {
    if (this.#automated && native) return native.paramValue(this.#node, this.#index)
    return Math.min(this.#max, Math.max(this.#min, this.#value))
  }
  set value(value: number) {
    const v = Math.fround(finite('AudioParam.value', value))
    this.#value = v
    native?.automate(this.#node, this.#index, 0, v, 0, 0)
  }

  get [ID](): [number, number] {
    this.#automated = true
    return [this.#node, this.#index]
  }

  get [CONTEXT](): BaseAudioContext {
    return this.#owner[CONTEXT]
  }

  [CURVED](): boolean {
    return this.#curve !== null && this.#curve[1] >= this.#owner[CONTEXT].currentTime
  }

  #automate(op: number, value: number, at: number, extra = 0): this {
    this.#automated = true
    native?.automate(this.#node, this.#index, op, value, at, extra)
    return this
  }

  setValueAtTime(value: number, startTime: number): this {
    return this.#automate(1, finite('setValueAtTime', value), time('setValueAtTime', startTime))
  }

  linearRampToValueAtTime(value: number, endTime: number): this {
    return this.#automate(2, finite('linearRampToValueAtTime', value), time('linearRampToValueAtTime', endTime))
  }

  exponentialRampToValueAtTime(value: number, endTime: number): this {
    const v = finite('exponentialRampToValueAtTime', value)
    if (v === 0) throw new RangeError("Failed to execute 'exponentialRampToValueAtTime': the float target value provided (0) should not be in the " +
        "range (-1.40130e-45, 1.40130e-45).")
    return this.#automate(3, v, time('exponentialRampToValueAtTime', endTime))
  }

  setTargetAtTime(target: number, startTime: number, timeConstant: number): this {
    const tc = finite('setTargetAtTime', timeConstant)
    if (tc < 0) throw new RangeError("Failed to execute 'setTargetAtTime': the time constant must be non-negative.")
    return this.#automate(4, finite('setTargetAtTime', target), time('setTargetAtTime', startTime), tc)
  }

  setValueCurveAtTime(values: ArrayLike<number>, startTime: number, duration: number): this {
    const curve = Float32Array.from(values as ArrayLike<number>)
    if (curve.length < 2) throw new DOMException("Failed to execute 'setValueCurveAtTime': the curve must have at least two values.", 'InvalidStateError')
    for (const v of curve) finite('setValueCurveAtTime', v)
    const at = time('setValueCurveAtTime', startTime)
    const d = finite('setValueCurveAtTime', duration)
    if (d <= 0) throw new RangeError("Failed to execute 'setValueCurveAtTime': the duration must be positive.")
    this.#automated = true
    this.#curve = [at, at + d]
    native?.automateCurve(this.#node, this.#index, curve, at, d)
    return this
  }

  cancelScheduledValues(cancelTime: number): this {
    const at = time('cancelScheduledValues', cancelTime)
    if (this.#curve && at <= this.#curve[0]) this.#curve = null
    return this.#automate(5, 0, at)
  }

  cancelAndHoldAtTime(cancelTime: number): this {
    const at = time('cancelAndHoldAtTime', cancelTime)
    if (this.#curve) this.#curve = at <= this.#curve[0] ? null : [this.#curve[0], Math.min(this.#curve[1], at)]
    return this.#automate(6, 0, at)
  }
}
tag(AudioParam)
