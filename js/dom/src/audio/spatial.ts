import { DOMException } from '../core/exception'
import { illegal, KEY, tag } from '../core/host'
import type { BaseAudioContext } from './context'
import { AudioNode, checkContext, Kind, params, type ParamSpec } from './nodes'
import type { AudioParam } from './param'
import { CONTEXT, CURVED, ID, native, newId } from './shared'

function float(what: string, value: unknown): number {
  const n = Number(value)
  if (!Number.isFinite(n)) throw new TypeError(`Failed to execute '${what}': The provided float value is non-finite.`)
  return n
}

function setVector(what: string, owner: string, list: AudioParam[], values: unknown[]): void {
  const v = values.map((x) => float(what, x))
  if (list.some((p) => p[CURVED]())) throw new DOMException(`Failed to execute '${what}' on '${owner}': an automation curve is set on one of its ` +
      `AudioParams.`, 'NotSupportedError')
  for (const [i, p] of list.entries()) p.value = v[i]!
}

export class AudioListener {
  readonly [ID]: number
  readonly #context: BaseAudioContext
  readonly positionX: AudioParam
  readonly positionY: AudioParam
  readonly positionZ: AudioParam
  readonly forwardX: AudioParam
  readonly forwardY: AudioParam
  readonly forwardZ: AudioParam
  readonly upX: AudioParam
  readonly upY: AudioParam
  readonly upZ: AudioParam

  constructor(token: unknown, context: BaseAudioContext) {
    illegal(token)
    this.#context = context
    this[ID] = newId()
    native?.createNode(context[ID], this[ID], Kind.Listener)
    const names = ['positionX', 'positionY', 'positionZ', 'forwardX', 'forwardY', 'forwardZ', 'upX', 'upY', 'upZ']
    const list = params(this, undefined, names.map((name, i): ParamSpec => [name, [0, 0, 0, 0, 0, -1, 0, 1, 0][i]!]))
    ;[this.positionX, this.positionY, this.positionZ, this.forwardX, this.forwardY, this.forwardZ, this.upX, this.upY, this.upZ] = list as
        [AudioParam, AudioParam, AudioParam, AudioParam, AudioParam, AudioParam, AudioParam, AudioParam, AudioParam]
  }

  get [CONTEXT](): BaseAudioContext {
    return this.#context
  }

  setPosition(x: number, y: number, z: number): void {
    setVector('setPosition', 'AudioListener', [this.positionX, this.positionY, this.positionZ], [x, y, z])
  }

  setOrientation(x: number, y: number, z: number, xUp: number, yUp: number, zUp: number): void {
    setVector('setOrientation', 'AudioListener', [this.forwardX, this.forwardY, this.forwardZ, this.upX, this.upY, this.upZ], [x, y, z, xUp, yUp, zUp])
  }
}
tag(AudioListener)

const PANNING_MODELS = ['equalpower', 'HRTF']
const DISTANCE_MODELS = ['linear', 'inverse', 'exponential']
const COUNT_MODES = ['max', 'clamped-max', 'explicit']

interface PannerOptions {
  panningModel?: string
  distanceModel?: string
  positionX?: number
  positionY?: number
  positionZ?: number
  orientationX?: number
  orientationY?: number
  orientationZ?: number
  refDistance?: number
  maxDistance?: number
  rolloffFactor?: number
  coneInnerAngle?: number
  coneOuterAngle?: number
  coneOuterGain?: number
  channelCount?: number
  channelCountMode?: string
  channelInterpretation?: string
}

function checkEnums(options: PannerOptions): void {
  for (const [key, list] of [['panningModel', PANNING_MODELS], ['distanceModel', DISTANCE_MODELS], ['channelCountMode', COUNT_MODES]] as const) {
    const given = options[key]
    if (given !== undefined && !list.includes(String(given))) throw new TypeError(`Failed to construct 'PannerNode': The provided value ` +
        `'${given}' is not a valid enum value of type ` +
        `${key === 'channelCountMode' ? 'ChannelCountMode' : key === 'panningModel' ? 'PanningModelType' : 'DistanceModelType'}.`)
  }
}

function double(property: string, value: unknown): number {
  const n = Number(value)
  if (!Number.isFinite(n)) throw new TypeError(`Failed to set the '${property}' property on 'PannerNode': The provided double value is non-finite.`)
  return n
}

export class PannerNode extends AudioNode {
  readonly positionX: AudioParam
  readonly positionY: AudioParam
  readonly positionZ: AudioParam
  readonly orientationX: AudioParam
  readonly orientationY: AudioParam
  readonly orientationZ: AudioParam
  #panningModel = 'equalpower'
  #distanceModel = 'inverse'
  #refDistance = 1
  #maxDistance = 10000
  #rolloffFactor = 1
  #coneInnerAngle = 360
  #coneOuterAngle = 360
  #coneOuterGain = 0
  #channelCount = 2
  #channelCountMode = 'clamped-max'

  constructor(context: BaseAudioContext, options?: PannerOptions) {
    checkContext(context)
    super(KEY, context, Kind.Panner)
    Object.defineProperties(this, {
      channelCount: { get: () => this.#channelCount, set: (v: unknown) => this.#setChannelCount(v), enumerable: true, configurable: true },
      channelCountMode: { get: () => this.#channelCountMode, set: (v: unknown) => this.#setChannelCountMode(v), enumerable: true, configurable: true },
    })
    ;[this.positionX, this.positionY, this.positionZ, this.orientationX, this.orientationY, this.orientationZ] = params(this, options, [
      ['positionX', 0], ['positionY', 0], ['positionZ', 0], ['orientationX', 1], ['orientationY', 0], ['orientationZ', 0],
    ]) as [AudioParam, AudioParam, AudioParam, AudioParam, AudioParam, AudioParam]
    if (options) {
      checkEnums(options)
      this.#apply(options)
    }
    this.#send()
  }

  #apply(options: PannerOptions): void {
    if (options.channelCount !== undefined) this.#setChannelCount(options.channelCount)
    if (options.channelCountMode !== undefined) this.#setChannelCountMode(options.channelCountMode)
    if (options.channelInterpretation !== undefined) this.channelInterpretation = String(options.channelInterpretation)
    if (options.panningModel !== undefined) this.#panningModel = String(options.panningModel)
    if (options.distanceModel !== undefined) this.#distanceModel = String(options.distanceModel)
    if (options.refDistance !== undefined) this.refDistance = options.refDistance
    if (options.maxDistance !== undefined) this.maxDistance = options.maxDistance
    if (options.rolloffFactor !== undefined) this.rolloffFactor = options.rolloffFactor
    if (options.coneInnerAngle !== undefined) this.coneInnerAngle = options.coneInnerAngle
    if (options.coneOuterAngle !== undefined) this.coneOuterAngle = options.coneOuterAngle
    if (options.coneOuterGain !== undefined) this.coneOuterGain = options.coneOuterGain
  }

  #setChannelCount(value: unknown): void {
    const n = Math.trunc(Number(value))
    if (!(n >= 1 && n <= 2)) throw new DOMException(`Failed to set the 'channelCount' property on 'AudioNode': The channelCount provided (${value}) ` +
        `is outside the range [1, 2].`, 'NotSupportedError')
    this.#channelCount = n
  }

  #setChannelCountMode(value: unknown): void {
    const mode = String(value)
    if (!COUNT_MODES.includes(mode)) return
    if (mode === 'max') throw new DOMException("Failed to set the 'channelCountMode' property on 'AudioNode': Panner: 'max' is not allowed",
        'NotSupportedError')
    this.#channelCountMode = mode
  }

  #send(): void {
    native?.setPanner(
      this[ID],
      this.#panningModel === 'HRTF',
      DISTANCE_MODELS.indexOf(this.#distanceModel),
      this.#refDistance,
      this.#maxDistance,
      this.#rolloffFactor,
      this.#coneInnerAngle,
      this.#coneOuterAngle,
      this.#coneOuterGain,
    )
  }

  get panningModel(): string {
    return this.#panningModel
  }
  set panningModel(value: string) {
    const model = String(value)
    if (!PANNING_MODELS.includes(model)) return
    this.#panningModel = model
    this.#send()
  }

  get distanceModel(): string {
    return this.#distanceModel
  }
  set distanceModel(value: string) {
    const model = String(value)
    if (!DISTANCE_MODELS.includes(model)) return
    this.#distanceModel = model
    this.#send()
  }

  get refDistance(): number {
    return this.#refDistance
  }
  set refDistance(value: number) {
    const v = double('refDistance', value)
    if (v < 0) throw new RangeError(`Failed to set the 'refDistance' property on 'PannerNode': The refDistance provided (${v}) is less than the ` +
        `minimum bound (0).`)
    this.#refDistance = v
    this.#send()
  }

  get maxDistance(): number {
    return this.#maxDistance
  }
  set maxDistance(value: number) {
    const v = double('maxDistance', value)
    if (v <= 0) throw new RangeError(`Failed to set the 'maxDistance' property on 'PannerNode': The maxDistance provided (${v}) should be greater than 0.`)
    this.#maxDistance = v
    this.#send()
  }

  get rolloffFactor(): number {
    return this.#rolloffFactor
  }
  set rolloffFactor(value: number) {
    const v = double('rolloffFactor', value)
    if (v < 0) throw new RangeError(`Failed to set the 'rolloffFactor' property on 'PannerNode': The rolloffFactor provided (${v}) is less than the ` +
        `minimum bound (0).`)
    this.#rolloffFactor = v
    this.#send()
  }

  get coneInnerAngle(): number {
    return this.#coneInnerAngle
  }
  set coneInnerAngle(value: number) {
    this.#coneInnerAngle = double('coneInnerAngle', value)
    this.#send()
  }

  get coneOuterAngle(): number {
    return this.#coneOuterAngle
  }
  set coneOuterAngle(value: number) {
    this.#coneOuterAngle = double('coneOuterAngle', value)
    this.#send()
  }

  get coneOuterGain(): number {
    return this.#coneOuterGain
  }
  set coneOuterGain(value: number) {
    const v = double('coneOuterGain', value)
    if (v < 0 || v > 1) throw new DOMException(`Failed to set the 'coneOuterGain' property on 'PannerNode': The coneOuterGain provided (${v}) is ` +
        `outside the range [0, 1].`, 'InvalidStateError')
    this.#coneOuterGain = v
    this.#send()
  }

  setPosition(x: number, y: number, z: number): void {
    setVector('setPosition', 'PannerNode', [this.positionX, this.positionY, this.positionZ], [x, y, z])
  }

  setOrientation(x: number, y: number, z: number): void {
    setVector('setOrientation', 'PannerNode', [this.orientationX, this.orientationY, this.orientationZ], [x, y, z])
  }
}
tag(PannerNode)
