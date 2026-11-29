import { DOMException } from '../core/exception'
import { defineHandlers, EventTarget } from '../core/event'
import { illegal, KEY, tag } from '../core/host'
import { MediaStream, syntheticTrack, trackSource, watchTrack } from '../media/stream'
import { AudioBuffer } from './buffer'
import { AudioContext, BaseAudioContext } from './context'
import { AudioParam } from './param'
import { CONTEXT, finite, ID, native, newId, type ParamOwner, playing, releasedNodes, releasedWaves, time, UPLOAD, warnOnce } from './shared'

export enum Kind {
  Gain = 1,
  Oscillator = 2,
  BufferSource = 3,
  StereoPanner = 4,
  ConstantSource = 5,
  Through = 6,
  Stream = 7,
  Panner = 8,
  Listener = 9,
  Biquad = 10,
  Delay = 11,
  WaveShaper = 12,
  Compressor = 13,
  Convolver = 14,
  Analyser = 15,
  StreamOut = 16,
}

export class AudioNode extends EventTarget {
  readonly [ID]: number
  readonly #context: BaseAudioContext
  readonly #inputs: number
  readonly #outputs: number
  channelCount = 2
  channelCountMode = 'max'
  channelInterpretation = 'speakers'

  constructor(token: unknown, context: BaseAudioContext, kind: number, inputs = 1, outputs = 1, id?: number) {
    illegal(token)
    super()
    this.#context = context
    this.#inputs = inputs
    this.#outputs = outputs
    this[ID] = id ?? newId()
    if (kind > 0) {
      native?.createNode(context[ID], this[ID], kind)
      releasedNodes.register(this, this[ID], this)
    }
  }

  get context(): BaseAudioContext {
    return this.#context
  }
  get [CONTEXT](): BaseAudioContext {
    return this.#context
  }
  get numberOfInputs(): number {
    return this.#inputs
  }
  get numberOfOutputs(): number {
    return this.#outputs
  }

  connect<T extends AudioNode>(destination: T, output?: number, input?: number): T
  connect(destination: AudioParam, output?: number): undefined
  connect(destination: AudioNode | AudioParam, output = 0, _input = 0): AudioNode | undefined {
    if (Number(output) >= this.#outputs) throw new DOMException(`Failed to execute 'connect' on 'AudioNode': output index (${output}) exceeds ` +
        `number of outputs (${this.#outputs}).`, 'IndexSizeError')
    if (destination instanceof AudioParam) {
      if (destination[CONTEXT] !== this.#context) throw new DOMException("Failed to execute 'connect' on 'AudioNode': cannot connect to an " +
          "AudioParam belonging to a different audio context.", 'InvalidAccessError')
      const [node, index] = destination[ID]
      native?.connect(this[ID], node, index)
      return undefined
    }
    if (!(destination instanceof AudioNode)) throw new TypeError("Failed to execute 'connect' on 'AudioNode': parameter 1 is not of type 'AudioNode'.")
    if (destination.context !== this.#context) throw new DOMException("Failed to execute 'connect' on 'AudioNode': cannot connect to an AudioNode " +
        "belonging to a different audio context.", 'InvalidAccessError')
    if (destination.numberOfInputs === 0) throw new DOMException("Failed to execute 'connect' on 'AudioNode': the destination has no inputs.", 'IndexSizeError')
    native?.connect(this[ID], destination[ID], -1)
    return destination
  }

  disconnect(destination?: AudioNode | AudioParam | number, _output?: number, _input?: number): void {
    if (destination instanceof AudioParam) {
      const [node, index] = destination[ID]
      native?.disconnect(this[ID], node, index)
    } else if (destination instanceof AudioNode) {
      native?.disconnect(this[ID], destination[ID], -1)
    } else {
      native?.disconnect(this[ID], -1, -1)
    }
  }
}
tag(AudioNode)

export class AudioDestinationNode extends AudioNode {
  readonly #max: number

  constructor(token: unknown, context: BaseAudioContext, channels: number, id: number) {
    super(token, context, 0, 1, 0, id)
    this.#max = channels
    this.channelCount = channels
    this.channelCountMode = 'explicit'
  }

  get maxChannelCount(): number {
    return this.#max
  }
}
tag(AudioDestinationNode)

export type ParamSpec = [name: string, value: number, min?: number, max?: number]

export function params(owner: ParamOwner, options: object | undefined, specs: ParamSpec[]): AudioParam[] {
  return specs.map(([name, value, min = -3.4028234663852886e38, max = 3.4028234663852886e38], i) => {
    const p = new AudioParam(KEY, owner, i, value, min, max)
    const given = (options as Record<string, unknown> | undefined)?.[name]
    if (given !== undefined) p.value = Number(given)
    return p
  })
}

function defineParams(node: AudioNode, options: object | undefined, specs: ParamSpec[]): void {
  for (const [i, p] of params(node, options, specs).entries()) Object.defineProperty(node, specs[i]![0], { value: p, enumerable: true })
}

export class AudioScheduledSourceNode extends AudioNode {
  #started = false

  constructor(token: unknown, context: BaseAudioContext, kind: number) {
    super(token, context, kind, 0, 1)
  }

  start(when = 0, offset = 0, duration = -1): void {
    if (this.#started) throw new DOMException("Failed to execute 'start' on 'AudioScheduledSourceNode': cannot call start more than once.", 'InvalidStateError')
    const at = time('start', when)
    this.#started = true
    playing.set(this[ID], this)
    native?.start(this[ID], at, offset, duration)
  }

  stop(when = 0): void {
    if (!this.#started) throw new DOMException("Failed to execute 'stop' on 'AudioScheduledSourceNode': cannot call stop without calling start first.",
        'InvalidStateError')
    native?.stop(this[ID], time('stop', when))
  }
}
defineHandlers(AudioScheduledSourceNode.prototype, ['ended'])
tag(AudioScheduledSourceNode)

export class MediaStreamAudioSourceNode extends AudioNode {
  readonly #stream: MediaStream

  constructor(context: AudioContext, options: { mediaStream: MediaStream }) {
    if (!(context instanceof AudioContext)) throw new TypeError("Failed to construct 'MediaStreamAudioSourceNode': parameter 1 is not of type 'AudioContext'.")
    const stream = options?.mediaStream
    if (!(stream instanceof MediaStream)) throw new TypeError("Failed to construct 'MediaStreamAudioSourceNode': member mediaStream is not of type " +
        "'MediaStream'.")
    const tracks = stream.getAudioTracks().sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0))
    const track = tracks[0]
    if (!track) throw new DOMException("Failed to construct 'MediaStreamAudioSourceNode': MediaStream has no audio track", 'InvalidStateError')
    super(KEY, context, Kind.Stream, 0, 1)
    this.#stream = stream
    const node = this[ID]
    const bind = () => native?.streamNode(node, track.readyState === 'live' && track.enabled ? trackSource(track) : 0)
    bind()
    watchTrack(track, bind)
  }

  get mediaStream(): MediaStream {
    return this.#stream
  }
}
tag(MediaStreamAudioSourceNode)

export class MediaStreamAudioDestinationNode extends AudioNode {
  readonly #stream: MediaStream

  constructor(context: AudioContext, options?: { channelCount?: number; channelCountMode?: string; channelInterpretation?: string }) {
    if (!(context instanceof AudioContext)) throw new TypeError("Failed to construct 'MediaStreamAudioDestinationNode': parameter 1 is not of type 'AudioContext'.")
    if (options !== undefined && (options === null || typeof options !== 'object')) {
      throw new TypeError("Failed to construct 'MediaStreamAudioDestinationNode': The provided value is not of type 'AudioNodeOptions'.")
    }
    super(KEY, context, Kind.StreamOut, 1, 0)
    this.channelCountMode = 'explicit'
    if (options?.channelCount !== undefined) {
      const count = Math.trunc(Number(options.channelCount))
      if (!(count >= 1 && count <= 32)) throw new DOMException(`Failed to construct 'MediaStreamAudioDestinationNode': The channel count provided (${count}) is outside the range [1, 32].`, 'NotSupportedError')
      this.channelCount = count
    }
    if (options?.channelCountMode !== undefined) this.channelCountMode = String(options.channelCountMode)
    if (options?.channelInterpretation !== undefined) this.channelInterpretation = String(options.channelInterpretation)
    const source = native?.streamOut(this[ID]) ?? 0
    const settings = { deviceId: '', groupId: '', sampleRate: 48000, sampleSize: 32, channelCount: 2 }
    this.#stream = new MediaStream([syntheticTrack('audio', source, settings, () => native?.releaseSource(source))])
  }

  get stream(): MediaStream {
    return this.#stream
  }
}
tag(MediaStreamAudioDestinationNode)

const WAVES = ['sine', 'square', 'sawtooth', 'triangle']

export class OscillatorNode extends AudioScheduledSourceNode {
  readonly frequency: AudioParam
  readonly detune: AudioParam
  #type = 'sine'

  constructor(context: BaseAudioContext, options?: { type?: string; frequency?: number; detune?: number; periodicWave?: PeriodicWave }) {
    checkContext(context)
    super(KEY, context, Kind.Oscillator)
    const nyquist = context.sampleRate / 2
    ;[this.frequency, this.detune] = params(this, options, [['frequency', 440, -nyquist, nyquist], ['detune', 0, -153600, 153600]]) as [AudioParam, AudioParam]
    if (options?.periodicWave) {
      this.setPeriodicWave(options.periodicWave)
      return
    }
    const type = options?.type === undefined ? 'sine' : String(options.type)
    if (type === 'custom') throw new DOMException("Failed to construct 'OscillatorNode': A PeriodicWave must be specified if the type is set to " +
        "\"custom\"", 'InvalidStateError')
    if (!WAVES.includes(type)) throw new TypeError(`Failed to construct 'OscillatorNode': Failed to read the 'type' property from ` +
        `'OscillatorOptions': The provided value '${type}' is not a valid enum value of type OscillatorType.`)
    this.#use(type)
  }

  get type(): string {
    return this.#type
  }
  set type(value: string) {
    const type = String(value)
    if (type === 'custom') throw new DOMException("Failed to set the 'type' property on 'OscillatorNode': 'type' cannot be set directly to " +
        "'custom'. Use setPeriodicWave() to create a custom Oscillator type.", 'InvalidStateError')
    if (WAVES.includes(type)) this.#use(type)
  }

  #use(type: string): void {
    if (native && !native.setWave(this[ID], WAVES.indexOf(type), this.context.sampleRate)) throw new RangeError("Failed to set the 'type' property " +
        "on 'OscillatorNode': there is not enough audio memory for its wave.")
    this.#type = type
  }

  setPeriodicWave(wave: PeriodicWave): void {
    if (!(wave instanceof PeriodicWave)) throw new TypeError("Failed to execute 'setPeriodicWave' on 'OscillatorNode': parameter 1 is not of type " +
        "'PeriodicWave'.")
    native?.setPeriodicWave(this[ID], wave[ID])
    this.#type = 'custom'
  }
}
tag(OscillatorNode)

export class PeriodicWave {
  readonly [ID]: number

  constructor(context: BaseAudioContext, options?: { real?: ArrayLike<number>; imag?: ArrayLike<number>; disableNormalization?: boolean }) {
    checkContext(context)
    const what = "Failed to construct 'PeriodicWave'"
    const floats = (values: ArrayLike<number>): Float32Array => {
      const array = Float32Array.from(values, Number)
      if (!array.every(Number.isFinite)) throw new TypeError(`${what}: The provided float value is non-finite.`)
      return array
    }
    let real = options?.real === undefined ? undefined : floats(options.real)
    let imag = options?.imag === undefined ? undefined : floats(options.imag)
    if (real && imag && real.length !== imag.length) throw new DOMException(`${what}: The length of the real array (${real.length}) and length of ` +
        `the imaginary array (${imag.length}) must match.`, 'IndexSizeError')
    const given = real ?? imag
    if (given && given.length < 2) throw new DOMException(`${what}: The length of the ${real ? 'real' : 'imaginary'} array provided ` +
        `(${given.length}) is less than the minimum bound (2).`, 'IndexSizeError')
    real ??= given ? new Float32Array(given.length) : new Float32Array(2)
    imag ??= given ? new Float32Array(given.length) : new Float32Array([0, 1])
    real[0] = 0
    imag[0] = 0
    this[ID] = newId()
    if (native) {
      if (!native.createPeriodicWave(this[ID], real, imag, !options?.disableNormalization, context.sampleRate)) throw new RangeError(
          `${what}: there is not enough audio memory for its tables.`)
      releasedWaves.register(this, this[ID])
    }
  }
}
tag(PeriodicWave)

export class AudioBufferSourceNode extends AudioScheduledSourceNode {
  readonly playbackRate: AudioParam
  readonly detune: AudioParam
  #buffer: AudioBuffer | null = null
  #loop = false
  #loopStart = 0
  #loopEnd = 0

  constructor(context: BaseAudioContext, options?: { buffer?: AudioBuffer | null; playbackRate?: number; detune?: number; loop?: boolean;
      loopStart?: number; loopEnd?: number }) {
    checkContext(context)
    super(KEY, context, Kind.BufferSource)
    ;[this.playbackRate, this.detune] = params(this, options, [['playbackRate', 1], ['detune', 0]]) as [AudioParam, AudioParam]
    if (options?.buffer) this.buffer = options.buffer
    if (options?.loop !== undefined) this.loop = !!options.loop
    if (options?.loopStart !== undefined) this.loopStart = Number(options.loopStart)
    if (options?.loopEnd !== undefined) this.loopEnd = Number(options.loopEnd)
  }

  get buffer(): AudioBuffer | null {
    return this.#buffer
  }
  set buffer(value: AudioBuffer | null) {
    if (value !== null && !(value instanceof AudioBuffer)) throw new TypeError("Failed to set the 'buffer' property on 'AudioBufferSourceNode': The " +
        "provided value is not of type 'AudioBuffer'.")
    this.#buffer = value
    if (playing.has(this[ID])) native?.setBuffer(this[ID], value ? value[UPLOAD]() : 0)
  }

  get loop(): boolean {
    return this.#loop
  }
  set loop(value: boolean) {
    this.#loop = !!value
    this.#sendLoop()
  }
  get loopStart(): number {
    return this.#loopStart
  }
  set loopStart(value: number) {
    this.#loopStart = finite('loopStart', value)
    this.#sendLoop()
  }
  get loopEnd(): number {
    return this.#loopEnd
  }
  set loopEnd(value: number) {
    this.#loopEnd = finite('loopEnd', value)
    this.#sendLoop()
  }

  #sendLoop(): void {
    native?.setLoop(this[ID], this.#loop, this.#loopStart, this.#loopEnd)
  }

  override start(when = 0, offset = 0, duration?: number): void {
    const o = time('start', offset)
    const d = duration === undefined ? -1 : time('start', duration)
    if (this.#buffer) native?.setBuffer(this[ID], this.#buffer[UPLOAD]())
    super.start(when, o, d)
  }
}
tag(AudioBufferSourceNode)

type NodeClass = new (context: BaseAudioContext, options?: object) => AudioNode

function nodeClass(name: string, kind: Kind, specs: ParamSpec[], extra?: (node: AudioNode) => void, Base: typeof AudioNode = AudioNode): NodeClass {
  const cls = class extends Base {
    constructor(context: BaseAudioContext, options?: object) {
      checkContext(context)
      super(KEY, context, kind)
      if (kind === Kind.Through) warnOnce(name, `${name} is not rendered yet: its input passes through unchanged`)
      defineParams(this, options, specs)
      extra?.(this)
    }
  }
  Object.defineProperty(cls, 'name', { value: name })
  tag(cls, name)
  return cls
}

export const GainNode = nodeClass('GainNode', Kind.Gain, [['gain', 1]])
export const StereoPannerNode = nodeClass('StereoPannerNode', Kind.StereoPanner, [['pan', 0, -1, 1]])
export const ConstantSourceNode = nodeClass('ConstantSourceNode', Kind.ConstantSource, [['offset', 1]], undefined, AudioScheduledSourceNode as typeof AudioNode)
const FILTER_TYPES = ['lowpass', 'highpass', 'bandpass', 'lowshelf', 'highshelf', 'peaking', 'notch', 'allpass']
const DETUNE_RANGE = 1200 * Math.log2(3.4028234663852886e38)

export class BiquadFilterNode extends AudioNode {
  #type = 'lowpass'
  declare readonly frequency: AudioParam
  declare readonly detune: AudioParam
  declare readonly Q: AudioParam
  declare readonly gain: AudioParam

  constructor(context: BaseAudioContext, options?: { type?: string; frequency?: number; detune?: number; Q?: number; gain?: number }) {
    checkContext(context)
    super(KEY, context, Kind.Biquad)
    const specs: ParamSpec[] = [['frequency', 350, 0, context.sampleRate / 2], ['detune', 0, -DETUNE_RANGE, DETUNE_RANGE], ['Q', 1],
      ['gain', 0, -3.4028234663852886e38, 40 * Math.log10(3.4028234663852886e38)]]
    defineParams(this, options, specs)
    if (options?.type !== undefined) this.type = options.type
  }

  get type(): string {
    return this.#type
  }
  set type(value: string) {
    const code = FILTER_TYPES.indexOf(String(value))
    if (code < 0) return
    this.#type = FILTER_TYPES[code]!
    native?.setFilterType(this[ID], code)
  }

  getFrequencyResponse(frequencyHz: Float32Array, magResponse: Float32Array, phaseResponse: Float32Array): void {
    for (const [name, array] of [['frequencyHz', frequencyHz], ['magResponse', magResponse], ['phaseResponse', phaseResponse]] as const) {
      if (!(array instanceof Float32Array)) throw new TypeError(`Failed to execute 'getFrequencyResponse' on 'BiquadFilterNode': parameter ${name} ` +
          `is not of type 'Float32Array'.`)
    }
    if (magResponse.length !== frequencyHz.length || phaseResponse.length !== frequencyHz.length) {
      throw new DOMException("Failed to execute 'getFrequencyResponse' on 'BiquadFilterNode': the three arrays are not the same length.", 'InvalidAccessError')
    }
    if (!native) return
    const n = frequencyHz.length
    const response = native.biquadResponse(FILTER_TYPES.indexOf(this.#type), this.frequency.value, this.detune.value, this.Q.value, this.gain.value,
        this.context.sampleRate, frequencyHz)
    magResponse.set(response.subarray(0, n))
    phaseResponse.set(response.subarray(n, 2 * n))
  }
}
tag(BiquadFilterNode)

export class DelayNode extends AudioNode {
  declare readonly delayTime: AudioParam

  constructor(context: BaseAudioContext, options?: { maxDelayTime?: number; delayTime?: number }) {
    checkContext(context)
    const max = Number(options?.maxDelayTime ?? 1)
    if (!Number.isFinite(max)) throw new TypeError("Failed to construct 'DelayNode': The provided double value is non-finite.")
    if (!(max > 0 && max < 180)) throw new DOMException(`Failed to construct 'DelayNode': The max delay time provided (${options?.maxDelayTime}) is ` +
        `outside the range (0, 180).`, 'NotSupportedError')
    super(KEY, context, Kind.Delay)
    if (native && !native.setDelayMax(this[ID], max, context.sampleRate)) {
      releasedNodes.unregister(this)
      native.release(this[ID])
      throw new RangeError(`Failed to construct 'DelayNode': there is not enough audio memory for a ${max} s delay line.`)
    }
    const [delayTime] = params(this, options, [['delayTime', 0, 0, max]])
    Object.defineProperty(this, 'delayTime', { value: delayTime, enumerable: true })
  }
}
tag(DelayNode)

const OVERSAMPLE: Record<string, number> = { none: 0, '2x': 2, '4x': 4 }

export class WaveShaperNode extends AudioNode {
  #curve: Float32Array | null = null
  #oversample = 'none'

  constructor(context: BaseAudioContext, options?: { curve?: ArrayLike<number> | null; oversample?: string }) {
    checkContext(context)
    super(KEY, context, Kind.WaveShaper)
    if (options?.curve != null) this.curve = Float32Array.from(options.curve)
    if (options?.oversample !== undefined) this.oversample = options.oversample
  }

  get curve(): Float32Array | null {
    return this.#curve
  }
  set curve(value: Float32Array | null) {
    if (value === null) {
      this.#curve = null
      native?.setCurve(this[ID], null)
      return
    }
    if (!(value instanceof Float32Array)) throw new TypeError("Failed to set the 'curve' property on 'WaveShaperNode': The provided value is not of " +
        "type 'Float32Array'.")
    if (value.length < 2) throw new DOMException(`Failed to set the 'curve' property on 'WaveShaperNode': The curve length provided ` +
        `(${value.length}) is less than the minimum bound (2).`, 'InvalidStateError')
    this.#curve = value.slice()
    native?.setCurve(this[ID], this.#curve)
  }

  get oversample(): string {
    return this.#oversample
  }
  set oversample(value: string) {
    const code = OVERSAMPLE[String(value)]
    if (code === undefined) return
    this.#oversample = String(value)
    native?.setOversample(this[ID], code)
  }
}
tag(WaveShaperNode)

export class DynamicsCompressorNode extends AudioNode {
  declare readonly threshold: AudioParam
  declare readonly knee: AudioParam
  declare readonly ratio: AudioParam
  declare readonly attack: AudioParam
  declare readonly release: AudioParam

  constructor(context: BaseAudioContext, options?: object) {
    checkContext(context)
    super(KEY, context, Kind.Compressor)
    const specs: ParamSpec[] = [['threshold', -24, -100, 0], ['knee', 30, 0, 40], ['ratio', 12, 1, 20], ['attack', 0.003, 0, 1], ['release', 0.25, 0, 1]]
    defineParams(this, options, specs)
    this.channelCountMode = 'clamped-max'
  }

  get reduction(): number {
    return native ? native.reduction(this[ID]) : 0
  }
}
tag(DynamicsCompressorNode)

export class ConvolverNode extends AudioNode {
  #buffer: AudioBuffer | null = null
  #normalize = true

  constructor(context: BaseAudioContext, options?: { buffer?: AudioBuffer | null; disableNormalization?: boolean }) {
    checkContext(context)
    super(KEY, context, Kind.Convolver)
    this.channelCountMode = 'clamped-max'
    this.#normalize = !options?.disableNormalization
    if (options?.buffer != null) this.buffer = options.buffer
  }

  get normalize(): boolean {
    return this.#normalize
  }
  set normalize(value: boolean) {
    this.#normalize = Boolean(value)
  }

  get buffer(): AudioBuffer | null {
    return this.#buffer
  }
  set buffer(value: AudioBuffer | null) {
    const what = "Failed to set the 'buffer' property on 'ConvolverNode'"
    if (value === null) {
      this.#buffer = null
      native?.setImpulse(this[ID], 0, this.#normalize)
      return
    }
    if (!(value instanceof AudioBuffer)) throw new TypeError(`${what}: The provided value is not of type 'AudioBuffer'.`)
    if (value.sampleRate !== this.context.sampleRate) throw new DOMException(`${what}: The buffer sample rate (${value.sampleRate}) does not match ` +
        `the context rate (${this.context.sampleRate}).`, 'NotSupportedError')
    const channels = value.numberOfChannels
    if (channels !== 1 && channels !== 2 && channels !== 4) throw new DOMException(`${what}: The buffer must have 1, 2, or 4 channels, not ` +
        `${channels}.`, 'NotSupportedError')
    if (channels === 4) throw new DOMException(`${what}: true stereo (4-channel) impulse responses are not supported yet.`, 'NotSupportedError')
    if (native && !native.setImpulse(this[ID], value[UPLOAD](), this.#normalize)) throw new RangeError(`${what}: there is not enough audio memory ` +
        `for this impulse response.`)
    this.#buffer = value
  }
}
tag(ConvolverNode)

export class AnalyserNode extends AudioNode {
  #fftSize = 2048
  #minDecibels = -100
  #maxDecibels = -30
  #smoothing = 0.8

  constructor(context: BaseAudioContext, options?: { fftSize?: number; minDecibels?: number; maxDecibels?: number; smoothingTimeConstant?: number }) {
    checkContext(context)
    super(KEY, context, Kind.Analyser)
    if (options?.fftSize !== undefined) this.fftSize = options.fftSize
    if (options?.minDecibels !== undefined || options?.maxDecibels !== undefined) this.#decibels(Number(options.minDecibels ?? this.#minDecibels),
        Number(options.maxDecibels ?? this.#maxDecibels))
    if (options?.smoothingTimeConstant !== undefined) this.smoothingTimeConstant = options.smoothingTimeConstant
  }

  #decibels(min: number, max: number): void {
    if (!(min < max)) throw new DOMException(`Failed to set the decibel range on 'AnalyserNode': minDecibels (${min}) must be less than maxDecibels ` +
        `(${max}).`, 'IndexSizeError')
    this.#minDecibels = min
    this.#maxDecibels = max
  }

  get fftSize(): number {
    return this.#fftSize
  }
  set fftSize(value: number) {
    const n = Math.trunc(Number(value))
    if (!(n >= 32 && n <= 32768 && (n & (n - 1)) === 0)) throw new DOMException(`Failed to set the 'fftSize' property on 'AnalyserNode': The value ` +
        `provided (${value}) is not a power of two in [32, 32768].`, 'IndexSizeError')
    this.#fftSize = n
  }
  get frequencyBinCount(): number {
    return this.#fftSize / 2
  }
  get minDecibels(): number {
    return this.#minDecibels
  }
  set minDecibels(value: number) {
    this.#decibels(Number(value), this.#maxDecibels)
  }
  get maxDecibels(): number {
    return this.#maxDecibels
  }
  set maxDecibels(value: number) {
    this.#decibels(this.#minDecibels, Number(value))
  }
  get smoothingTimeConstant(): number {
    return this.#smoothing
  }
  set smoothingTimeConstant(value: number) {
    const v = Number(value)
    if (!(v >= 0 && v <= 1)) throw new DOMException(`Failed to set the 'smoothingTimeConstant' property on 'AnalyserNode': The value provided ` +
        `(${value}) is outside the range [0, 1].`, 'IndexSizeError')
    this.#smoothing = v
  }

  #read(what: number, target: Float32Array | Uint8Array, Kind: typeof Float32Array | typeof Uint8Array, method: string): void {
    if (!(target instanceof Kind)) throw new TypeError(`Failed to execute '${method}' on 'AnalyserNode': parameter 1 is not of type '${Kind.name}'.`)
    if (!native) return
    const data = native.analyse(this[ID], what, this.#fftSize, this.#smoothing, this.#minDecibels, this.#maxDecibels)
    if (data) target.set(data.subarray(0, Math.min(target.length, data.length)) as never)
  }
  getFloatTimeDomainData(array: Float32Array): void {
    this.#read(0, array, Float32Array, 'getFloatTimeDomainData')
  }
  getByteTimeDomainData(array: Uint8Array): void {
    this.#read(1, array, Uint8Array, 'getByteTimeDomainData')
  }
  getFloatFrequencyData(array: Float32Array): void {
    this.#read(2, array, Float32Array, 'getFloatFrequencyData')
  }
  getByteFrequencyData(array: Uint8Array): void {
    this.#read(3, array, Uint8Array, 'getByteFrequencyData')
  }
}
tag(AnalyserNode)

export function checkContext(context: unknown): void {
  if (!(context instanceof BaseAudioContext)) throw new TypeError("Failed to construct the node: parameter 1 is not of type 'BaseAudioContext'.")
}
