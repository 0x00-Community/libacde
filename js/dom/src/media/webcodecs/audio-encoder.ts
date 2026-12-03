import { DOMException } from '../../core/exception'
import { defineHandlers } from '../../core/event'
import { tag } from '../../core/host'
import type { CodecEvent } from '../../native'
import { AudioData, audioSamples } from './audio-data'
import { EncodedAudioChunk } from './chunks'
import { CodecBase, codecsNative, QUEUED, CHECK_OPEN, CHECK_CONFIGURED, OPEN, ENQUEUE, FLUSH_QUEUE, RESET_CODEC, OUTPUT } from './codec'

interface OpusEncoderConfig {
  application?: 'voip' | 'audio' | 'lowdelay'
  complexity?: number
  format?: 'opus' | 'ogg'
  frameDuration?: number
  packetlossperc?: number
  signal?: 'auto' | 'music' | 'voice'
  usedtx?: boolean
  useinbandfec?: boolean
}

export interface AudioEncoderConfig {
  codec: string
  sampleRate: number
  numberOfChannels: number
  bitrate?: number
  bitrateMode?: 'constant' | 'variable'
  aac?: { format?: 'aac' | 'adts' }
  opus?: OpusEncoderConfig
}

const sorted = <T extends object>(value: T): T => Object.fromEntries(Object.entries(value).sort(([a], [b]) => a.localeCompare(b))) as T

function enumProblem(method: string, key: string, value: unknown, values: readonly string[]): string | null {
  if (value === undefined || values.includes(String(value))) return null
  return `Failed to execute '${method}' on 'AudioEncoder': Failed to read the '${key}' property: The provided value '${String(value)}' is not a valid enum value.`
}

function valid(config: AudioEncoderConfig, method: string): string | null {
  const read = (key: string) => `Failed to execute '${method}' on 'AudioEncoder': Failed to read the '${key}' property from 'AudioEncoderConfig': Required member is undefined.`
  if (config === null || typeof config !== 'object') return `Failed to execute '${method}' on 'AudioEncoder': parameter 1 is not of type 'AudioEncoderConfig'.`
  for (const key of ['codec', 'numberOfChannels', 'sampleRate'] as const) if (config[key] === undefined) return read(key)
  const problem =
    enumProblem(method, 'bitrateMode', config.bitrateMode, ['constant', 'variable']) ??
    enumProblem(method, 'format', config.aac?.format, ['aac', 'adts']) ??
    enumProblem(method, 'format', config.opus?.format, ['opus', 'ogg']) ??
    enumProblem(method, 'application', config.opus?.application, ['voip', 'audio', 'lowdelay']) ??
    enumProblem(method, 'signal', config.opus?.signal, ['auto', 'music', 'voice'])
  if (problem) return problem
  if (String(config.codec).trim() === '') return 'Invalid codec; codec is required.'
  if (!(Math.trunc(Number(config.sampleRate)) > 0)) return 'Invalid sample rate; it must be greater than zero.'
  if (!(Math.trunc(Number(config.numberOfChannels)) > 0)) return 'Invalid channel count; it must be greater than zero.'
  if (config.bitrate !== undefined && !(Number(config.bitrate) > 0)) return 'Invalid bitrate; it must be greater than zero.'
  return null
}

function copy(config: AudioEncoderConfig): AudioEncoderConfig {
  const out: AudioEncoderConfig = {
    bitrateMode: config.bitrateMode ?? 'variable',
    codec: String(config.codec),
    numberOfChannels: Math.trunc(Number(config.numberOfChannels)),
    sampleRate: Math.trunc(Number(config.sampleRate)),
  }
  if (config.bitrate !== undefined) out.bitrate = Math.trunc(Number(config.bitrate))
  if (config.aac !== undefined) out.aac = { format: config.aac?.format ?? 'aac' }
  if (config.opus !== undefined) {
    const o = config.opus ?? {}
    out.opus = sorted({
      application: o.application ?? 'audio',
      format: o.format ?? 'opus',
      frameDuration: o.frameDuration === undefined ? 20000 : Math.trunc(Number(o.frameDuration)),
      packetlossperc: o.packetlossperc === undefined ? 0 : Math.trunc(Number(o.packetlossperc)),
      signal: o.signal ?? 'auto',
      usedtx: Boolean(o.usedtx ?? false),
      useinbandfec: Boolean(o.useinbandfec ?? false),
      ...(o.complexity !== undefined && { complexity: Math.trunc(Number(o.complexity)) }),
    })
  }
  return sorted(out)
}

function nativeConfig(config: AudioEncoderConfig): object | null {
  if (config.bitrateMode === 'constant') return null
  const opus = config.opus
  if (opus && (opus.format === 'ogg' || opus.usedtx || opus.useinbandfec || (opus.packetlossperc ?? 0) > 0)) return null
  return {
    kind: 'audio-encoder',
    codec: String(config.codec).trim(),
    sampleRate: config.sampleRate,
    numberOfChannels: config.numberOfChannels,
    bitrate: config.bitrate,
    aacFormat: config.aac?.format,
    opusFrameDuration: opus?.frameDuration,
  }
}

const primings = new WeakMap<AudioEncoder, number>()

export function encoderPriming(encoder: AudioEncoder): number | undefined {
  return primings.get(encoder)
}

export class AudioEncoder extends CodecBase {
  readonly #output: (chunk: EncodedAudioChunk, metadata: object) => void
  #config: AudioEncoderConfig | null = null
  #described = false

  constructor(init: { output: (chunk: EncodedAudioChunk, metadata: object) => void; error: (error: DOMException) => void }) {
    if (arguments.length < 1) throw new TypeError("Failed to construct 'AudioEncoder': 1 argument required, but only 0 present.")
    if (typeof init?.output !== 'function') throw new TypeError("Failed to construct 'AudioEncoder': Failed to read the 'output' property: Required member is undefined.")
    super('AudioEncoder', init)
    this.#output = init.output
  }

  get encodeQueueSize(): number {
    return this[QUEUED]
  }

  configure(config: AudioEncoderConfig): void {
    const problem = valid(config, 'configure')
    if (problem) throw new TypeError(problem)
    this[CHECK_OPEN]('configure')
    this.#config = copy(config)
    this.#described = false
    this[OPEN](nativeConfig(this.#config))
  }

  encode(data: AudioData): void {
    if (!(data instanceof AudioData)) throw new TypeError("Failed to execute 'encode' on 'AudioEncoder': parameter 1 is not of type 'AudioData'.")
    if (data.format === null) throw new TypeError("Failed to execute 'encode' on 'AudioEncoder': Input audio buffer is detached.")
    this[CHECK_CONFIGURED]('encode')
    const planar = audioSamples(data)
    const { timestamp, sampleRate, numberOfChannels, numberOfFrames } = data
    this[ENQUEUE]((codecs, id) => codecs.encodeAudio(id, planar, timestamp, sampleRate, numberOfChannels, numberOfFrames))
  }

  flush(): Promise<void> {
    return this[FLUSH_QUEUE]()
  }

  reset(): void {
    this[RESET_CODEC]()
  }

  protected override [OUTPUT](event: CodecEvent): void {
    if (event.type !== 'chunk') return
    if (event.priming !== undefined) primings.set(this, event.priming)
    const chunk = new EncodedAudioChunk({ type: event.key ? 'key' : 'delta', timestamp: event.timestamp, ...(event.duration !== null && { duration: event.duration }), data: event.data })
    const metadata: Record<string, unknown> = {}
    if (!this.#described || event.description) {
      this.#described = true
      const config = this.#config!
      metadata.decoderConfig = sorted({
        codec: config.codec,
        numberOfChannels: config.numberOfChannels,
        sampleRate: config.sampleRate,
        ...(event.description && { description: new Uint8Array(event.description).buffer }),
      })
    }
    this.#output(chunk, metadata)
  }

  static isConfigSupported(config: AudioEncoderConfig): Promise<{ supported: boolean; config: AudioEncoderConfig }> {
    const problem = valid(config, 'isConfigSupported')
    if (problem) return Promise.reject(new TypeError(problem))
    const copied = copy(config)
    const native = nativeConfig(copied)
    let supported = false
    try {
      supported = native !== null && codecsNative().supported(native)
    } catch (error) {
      if (!(error instanceof DOMException)) throw error
    }
    return Promise.resolve({ supported, config: copied })
  }
}
defineHandlers(AudioEncoder.prototype, ['dequeue'])
tag(AudioEncoder)
