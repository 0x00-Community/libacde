import { bytesOf } from '../../core/encoding'
import { DOMException } from '../../core/exception'
import { defineHandlers } from '../../core/event'
import { tag } from '../../core/host'
import type { CodecEvent } from '../../native'
import { AudioData, audioData } from './audio-data'
import { chunkBytes, EncodedAudioChunk } from './chunks'
import { CodecBase, codecsNative, QUEUED, FAIL, CHECK_OPEN, CHECK_CONFIGURED, OPEN, ENQUEUE, FLUSH_QUEUE, RESET_CODEC, OUTPUT, FLUSHED } from './codec'

export interface AudioDecoderConfig {
  codec: string
  sampleRate: number
  numberOfChannels: number
  description?: ArrayBuffer | ArrayBufferView
}

function valid(config: AudioDecoderConfig, method: string): string | null {
  const read = (key: string) => `Failed to execute '${method}' on 'AudioDecoder': Failed to read the '${key}' property from 'AudioDecoderConfig': Required member is undefined.`
  if (config === null || typeof config !== 'object') return `Failed to execute '${method}' on 'AudioDecoder': parameter 1 is not of type 'AudioDecoderConfig'.`
  for (const key of ['codec', 'numberOfChannels', 'sampleRate'] as const) if (config[key] === undefined) return read(key)
  if (String(config.codec).trim() === '') return 'Invalid codec; codec is required.'
  if (!(Number(config.sampleRate) > 0)) return 'Invalid sample rate; it must be greater than zero.'
  if (!(Math.trunc(Number(config.numberOfChannels)) > 0)) return 'Invalid channel count; it must be greater than zero.'
  if (config.description !== undefined) {
    try {
      bytesOf(config.description)
    } catch {
      return "Failed to read the 'description' property from 'AudioDecoderConfig': The provided value is not of type '(ArrayBuffer or ArrayBufferView)'."
    }
  }
  return null
}

function copy(config: AudioDecoderConfig): AudioDecoderConfig {
  const out: AudioDecoderConfig = { codec: String(config.codec), sampleRate: Number(config.sampleRate), numberOfChannels: Math.trunc(Number(config.numberOfChannels)) }
  if (config.description !== undefined) out.description = bytesOf(config.description).slice()
  return out
}

function nativeConfig(config: AudioDecoderConfig): object {
  return {
    kind: 'audio-decoder',
    codec: String(config.codec).trim(),
    sampleRate: config.sampleRate,
    numberOfChannels: config.numberOfChannels,
    description: config.description === undefined ? undefined : Array.from(bytesOf(config.description)),
  }
}

export class AudioDecoder extends CodecBase {
  readonly #output: (data: AudioData) => void
  #needsKey = true

  constructor(init: { output: (data: AudioData) => void; error: (error: DOMException) => void }) {
    if (arguments.length < 1) throw new TypeError("Failed to construct 'AudioDecoder': 1 argument required, but only 0 present.")
    if (typeof init?.output !== 'function') throw new TypeError("Failed to construct 'AudioDecoder': Failed to read the 'output' property: Required member is undefined.")
    super('AudioDecoder', init)
    this.#output = init.output
  }

  get decodeQueueSize(): number {
    return this[QUEUED]
  }

  configure(config: AudioDecoderConfig): void {
    const problem = valid(config, 'configure')
    if (problem) throw new TypeError(problem)
    this[CHECK_OPEN]('configure')
    this.#needsKey = true
    this[OPEN](nativeConfig(copy(config)))
  }

  decode(chunk: EncodedAudioChunk): void {
    this[CHECK_CONFIGURED]('decode')
    if (!(chunk instanceof EncodedAudioChunk)) throw new TypeError("Failed to execute 'decode' on 'AudioDecoder': parameter 1 is not of type 'EncodedAudioChunk'.")
    if (this.#needsKey && chunk.type !== 'key') throw this[FAIL]('decode', 'A key frame is required after configure() or flush().', 'DataError')
    this.#needsKey = false
    const data = chunkBytes(chunk)
    this[ENQUEUE]((codecs, id) => codecs.decode(id, data, chunk.timestamp, chunk.duration ?? undefined, chunk.type === 'key'))
  }

  flush(): Promise<void> {
    return this[FLUSH_QUEUE]()
  }

  reset(): void {
    this[RESET_CODEC]()
  }

  protected override [FLUSHED](): void {
    this.#needsKey = true
  }

  protected override [OUTPUT](event: CodecEvent): void {
    if (event.type !== 'sound') return
    this.#output(audioData(event.data, event.sampleRate, event.channels, event.frames, event.timestamp))
  }

  static isConfigSupported(config: AudioDecoderConfig): Promise<{ supported: boolean; config: AudioDecoderConfig }> {
    const problem = valid(config, 'isConfigSupported')
    if (problem) return Promise.reject(new TypeError(problem))
    const copied = copy(config)
    let supported = false
    try {
      supported = codecsNative().supported(nativeConfig(copied))
    } catch (error) {
      if (!(error instanceof DOMException)) throw error
    }
    return Promise.resolve({ supported, config: copied })
  }
}
defineHandlers(AudioDecoder.prototype, ['dequeue'])
tag(AudioDecoder)
