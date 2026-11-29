import { DOMException } from '../core/exception'
import { defineHandlers, Event, EventTarget, fire } from '../core/event'
import { getters, host, illegal, KEY, queueTask, tag } from '../core/host'
import type { MediaStream } from '../media/stream'
import { AudioBuffer } from './buffer'
import {
  AnalyserNode,
  type AudioNode,
  AudioBufferSourceNode,
  AudioDestinationNode,
  BiquadFilterNode,
  ConstantSourceNode,
  ConvolverNode,
  DelayNode,
  DynamicsCompressorNode,
  GainNode,
  MediaStreamAudioDestinationNode,
  MediaStreamAudioSourceNode,
  OscillatorNode,
  PeriodicWave,
  StereoPannerNode,
  WaveShaperNode,
} from './nodes'
import { AudioListener, PannerNode } from './spatial'
import { ID, native, newId, playing, SET_STATE } from './shared'

interface OfflineShape {
  readonly channels: number
  readonly length: number
  readonly rate: number
}

export class BaseAudioContext extends EventTarget {
  readonly [ID]: number
  readonly #destination: AudioDestinationNode
  readonly #rate: number
  readonly #offline: boolean
  #listener: AudioListener | null = null
  #state: 'suspended' | 'running' | 'closed'
  #frozen = 0

  constructor(token: unknown, offline?: OfflineShape) {
    illegal(token)
    super()
    const what = offline ? 'OfflineAudioContext' : 'AudioContext'
    if (!native) throw new DOMException(`Failed to construct '${what}': audio is not available in this web.`, 'NotSupportedError')
    this[ID] = newId()
    const destination = newId()
    if (offline) native.createOfflineContext(this[ID], destination, offline.channels, offline.length, offline.rate)
    else native.createContext(this[ID], destination)
    this.#rate = offline ? offline.rate : native.sampleRate
    this.#offline = !!offline
    this.#state = 'suspended'
    this.#destination = new AudioDestinationNode(KEY, this, offline ? offline.channels : 2, destination)
  }

  get sampleRate(): number {
    return this.#rate
  }
  get currentTime(): number {
    if (!native) return this.#frozen
    if (this.#offline) return native.time(this[ID])
    if (this.#state !== 'running') return this.#frozen
    return native.time(this[ID])
  }
  get state(): string {
    return this.#state
  }
  get destination(): AudioDestinationNode {
    return this.#destination
  }
  get listener(): AudioListener {
    this.#listener ??= new AudioListener(KEY, this)
    return this.#listener
  }

  [SET_STATE](state: 'suspended' | 'running' | 'closed'): void {
    if (state === this.#state) return
    if (this.#state === 'running') this.#frozen = this.currentTime
    this.#state = state
    host.setTimer(0, () => fire(this, new Event('statechange')))
  }

  createGain(): AudioNode {
    return new GainNode(this)
  }
  createOscillator(): OscillatorNode {
    return new OscillatorNode(this)
  }
  createBufferSource(): AudioBufferSourceNode {
    return new AudioBufferSourceNode(this)
  }
  createStereoPanner(): AudioNode {
    return new StereoPannerNode(this)
  }
  createConstantSource(): AudioNode {
    return new ConstantSourceNode(this)
  }
  createBiquadFilter(): AudioNode {
    return new BiquadFilterNode(this)
  }
  createDynamicsCompressor(): AudioNode {
    return new DynamicsCompressorNode(this)
  }
  createDelay(maxDelayTime = 1): AudioNode {
    return new DelayNode(this, { maxDelayTime })
  }
  createWaveShaper(): AudioNode {
    return new WaveShaperNode(this)
  }
  createConvolver(): AudioNode {
    return new ConvolverNode(this)
  }
  createAnalyser(): AudioNode {
    return new AnalyserNode(this)
  }
  createPeriodicWave(real: ArrayLike<number>, imag: ArrayLike<number>, constraints?: { disableNormalization?: boolean }): PeriodicWave {
    return new PeriodicWave(this, { real, imag, ...constraints })
  }
  createBuffer(numberOfChannels: number, length: number, sampleRate: number): AudioBuffer {
    return new AudioBuffer({ numberOfChannels, length, sampleRate })
  }
  createChannelSplitter(): never {
    throw new DOMException('ChannelSplitterNode is not supported', 'NotSupportedError')
  }
  createChannelMerger(): never {
    throw new DOMException('ChannelMergerNode is not supported', 'NotSupportedError')
  }
  createPanner(): PannerNode {
    return new PannerNode(this)
  }
  createScriptProcessor(): never {
    throw new DOMException('ScriptProcessorNode is not supported', 'NotSupportedError')
  }

  decodeAudioData(audioData: ArrayBuffer, successCallback?: ((buffer: AudioBuffer) => void) | null,
    errorCallback?: ((error: DOMException) => void) | null): Promise<AudioBuffer> {
    if (!(audioData instanceof ArrayBuffer) && !ArrayBuffer.isView(audioData)) {
      return Promise.reject(new TypeError("Failed to execute 'decodeAudioData' on 'BaseAudioContext': parameter 1 is not of type 'ArrayBuffer'."))
    }
    const view = ArrayBuffer.isView(audioData) ? new Uint8Array(audioData.buffer, audioData.byteOffset, audioData.byteLength) : new Uint8Array(audioData)
    const id = newId()
    const decoding = native ? native.decode(id, view.slice().buffer, this.sampleRate) : Promise.reject(new Error('audio is not available'))
    return decoding.then(
      (info) => {
        const buffer = new AudioBuffer({ length: info.length, sampleRate: info.sampleRate, numberOfChannels: info.numberOfChannels }, id)
        if (typeof successCallback === 'function') successCallback(buffer)
        return buffer
      },
      (error: unknown) => {
        const failure = new DOMException(`Unable to decode audio data: ${(error as Error)?.message ?? error}`, 'EncodingError')
        if (typeof errorCallback === 'function') errorCallback(failure)
        throw failure
      },
    )
  }
}
getters(BaseAudioContext.prototype, { audioWorklet: undefined })
defineHandlers(BaseAudioContext.prototype, ['statechange'])
tag(BaseAudioContext)

export class AudioContext extends BaseAudioContext {
  #suspendedByUser = false

  constructor(_options?: { latencyHint?: unknown; sampleRate?: number; sinkId?: unknown }) {
    super(KEY)
    host.setTimer(0, () => {
      if (this.state === 'suspended' && !this.#suspendedByUser) this[SET_STATE]('running')
    })
  }

  get baseLatency(): number {
    return 512 / this.sampleRate
  }
  get outputLatency(): number {
    return 1024 / this.sampleRate
  }

  resume(): Promise<void> {
    if (this.state === 'closed') return Promise.reject(new DOMException('Cannot resume a closed AudioContext.', 'InvalidStateError'))
    this.#suspendedByUser = false
    if (this.state === 'suspended') {
      native?.setRunning(this[ID], true)
      this[SET_STATE]('running')
    }
    return Promise.resolve()
  }

  suspend(): Promise<void> {
    if (this.state === 'closed') return Promise.reject(new DOMException('Cannot suspend a closed AudioContext.', 'InvalidStateError'))
    this.#suspendedByUser = true
    this[SET_STATE]('suspended')
    native?.setRunning(this[ID], false)
    return Promise.resolve()
  }

  close(): Promise<void> {
    if (this.state === 'closed') return Promise.reject(new DOMException('The AudioContext is closed already.', 'InvalidStateError'))
    this[SET_STATE]('closed')
    native?.closeContext(this[ID])
    return Promise.resolve()
  }

  getOutputTimestamp(): { contextTime: number; performanceTime: number } {
    return { contextTime: this.currentTime, performanceTime: host.now() }
  }

  createMediaElementSource(): never {
    throw new DOMException('MediaElementAudioSourceNode is not supported', 'NotSupportedError')
  }
  createMediaStreamSource(mediaStream: MediaStream): MediaStreamAudioSourceNode {
    return new MediaStreamAudioSourceNode(this, { mediaStream })
  }
  createMediaStreamDestination(): MediaStreamAudioDestinationNode {
    return new MediaStreamAudioDestinationNode(this)
  }
}
getters(AudioContext.prototype, { sinkId: '' })
tag(AudioContext)

export function sourceEnded(id: number): void {
  const node = playing.get(id)
  if (!node) return
  playing.delete(id)
  fire(node, new Event('ended'))
}

export class OfflineAudioCompletionEvent extends Event {
  readonly #buffer: AudioBuffer

  constructor(type: string, init: { renderedBuffer: AudioBuffer; bubbles?: boolean; cancelable?: boolean; composed?: boolean }) {
    if (!(init?.renderedBuffer instanceof AudioBuffer)) {
      throw new TypeError("Failed to construct 'OfflineAudioCompletionEvent': Failed to read the 'renderedBuffer' property from " +
          "'OfflineAudioCompletionEventInit': Required member is undefined.")
    }
    super(type, init)
    this.#buffer = init.renderedBuffer
  }

  get renderedBuffer(): AudioBuffer {
    return this.#buffer
  }
}
tag(OfflineAudioCompletionEvent)

const MAX_OFFLINE_SAMPLES = 2 ** 28

function offlineShape(options: unknown, length: unknown, sampleRate: unknown): OfflineShape {
  const what = "Failed to construct 'OfflineAudioContext'"
  let channels: number, frames: number, rate: number
  if (typeof options === 'object' && options !== null) {
    const o = options as { numberOfChannels?: unknown; length?: unknown; sampleRate?: unknown }
    if (o.length === undefined) throw new TypeError(`${what}: Failed to read the 'length' property from 'OfflineAudioContextOptions': Required ` +
        `member is undefined.`)
    if (o.sampleRate === undefined) throw new TypeError(`${what}: Failed to read the 'sampleRate' property from 'OfflineAudioContextOptions': ` +
        `Required member is undefined.`)
    ;[channels, frames, rate] = [Number(o.numberOfChannels ?? 1), Number(o.length), Number(o.sampleRate)]
  } else {
    if (length === undefined || sampleRate === undefined) throw new TypeError(`${what}: 3 arguments required.`)
    ;[channels, frames, rate] = [Number(options), Number(length), Number(sampleRate)]
  }
  if (!Number.isFinite(channels) || !Number.isFinite(frames) || !Number.isFinite(rate)) throw new TypeError(`${what}: The provided value is non-finite.`)
  ;[channels, frames] = [Math.trunc(channels), Math.trunc(frames)]
  if (!(channels >= 1 && channels <= 32)) throw new DOMException(`${what}: The number of channels provided (${channels}) is outside the range [1, 32].`,
      'NotSupportedError')
  if (channels > 2) throw new DOMException(`${what}: rendering more than 2 channels is not supported yet.`, 'NotSupportedError')
  if (!(frames >= 1)) throw new DOMException(`${what}: The number of frames provided (${frames}) is less than the minimum bound (1).`, 'NotSupportedError')
  if (!(rate >= 3000 && rate <= 768000)) throw new DOMException(`${what}: The sample rate provided (${rate}) is outside the range [3000, 768000].`,
      'NotSupportedError')
  if (frames * channels > MAX_OFFLINE_SAMPLES) throw new DOMException(`${what}: ${frames} frames of ${channels} channels are more than an offline ` +
      `rendering may hold (${MAX_OFFLINE_SAMPLES} samples).`, 'NotSupportedError')
  return { channels, length: frames, rate }
}

export class OfflineAudioContext extends BaseAudioContext {
  readonly #length: number
  #rendering: Promise<AudioBuffer> | null = null

  constructor(options: unknown, length?: unknown, sampleRate?: unknown) {
    const shape = offlineShape(options, length, sampleRate)
    super(KEY, shape)
    this.#length = shape.length
  }

  get length(): number {
    return this.#length
  }

  startRendering(): Promise<AudioBuffer> {
    if (this.#rendering || this.state === 'closed') return Promise.reject(new DOMException("Failed to execute 'startRendering' on " +
        "'OfflineAudioContext': cannot call startRendering more than once", 'InvalidStateError'))
    const buffer = newId()
    this[SET_STATE]('running')
    this.#rendering = native!.startRendering(this[ID], buffer).then((info) => {
      const rendered = new AudioBuffer({ length: info.length, sampleRate: info.sampleRate, numberOfChannels: info.numberOfChannels }, buffer)
      for (const id of info.ended) sourceEnded(id)
      this[SET_STATE]('closed')
      queueTask(() => fire(this, new OfflineAudioCompletionEvent('complete', { renderedBuffer: rendered })))
      return rendered
    })
    return this.#rendering
  }

  suspend(_suspendTime: number): Promise<void> {
    return Promise.reject(new DOMException("Failed to execute 'suspend' on 'OfflineAudioContext': suspending an offline rendering is not supported " +
        "yet.", 'NotSupportedError'))
  }

  resume(): Promise<void> {
    return Promise.reject(new DOMException("Failed to execute 'resume' on 'OfflineAudioContext': the rendering is not suspended.", 'InvalidStateError'))
  }
}
defineHandlers(OfflineAudioContext.prototype, ['complete'])
tag(OfflineAudioContext)
