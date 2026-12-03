import { bytesOf } from '../../core/encoding'
import { DOMException } from '../../core/exception'
import { defineHandlers } from '../../core/event'
import { tag } from '../../core/host'
import { VideoFrame } from '../../dom/videoframe'
import type { CodecEvent } from '../../native'
import { chunkBytes, EncodedVideoChunk } from './chunks'
import { CodecBase, codecsNative, QUEUED, FAIL, CHECK_OPEN, CHECK_CONFIGURED, OPEN, ENQUEUE, FLUSH_QUEUE, RESET_CODEC, OUTPUT, FLUSHED } from './codec'

export interface VideoDecoderConfig {
  codec: string
  description?: ArrayBuffer | ArrayBufferView
  codedWidth?: number
  codedHeight?: number
  displayAspectWidth?: number
  displayAspectHeight?: number
  colorSpace?: object
  hardwareAcceleration?: 'no-preference' | 'prefer-hardware' | 'prefer-software'
  optimizeForLatency?: boolean
  rotation?: number
  flip?: boolean
}

function valid(config: VideoDecoderConfig, method: string): string | null {
  if (config === null || typeof config !== 'object') return `Failed to execute '${method}' on 'VideoDecoder': parameter 1 is not of type 'VideoDecoderConfig'.`
  if (config.codec === undefined) return `Failed to execute '${method}' on 'VideoDecoder': Failed to read the 'codec' property from 'VideoDecoderConfig': Required member is undefined.`
  if (String(config.codec).trim() === '') return 'Invalid codec; codec is required.'
  if ((config.codedWidth === undefined) !== (config.codedHeight === undefined)) return 'Invalid config; codedWidth and codedHeight must both be given or both be left out.'
  if (config.codedWidth !== undefined && (!(Number(config.codedWidth) > 0) || !(Number(config.codedHeight) > 0))) return 'Invalid coded size; codedWidth and codedHeight must be positive.'
  if ((config.displayAspectWidth === undefined) !== (config.displayAspectHeight === undefined)) return 'Invalid config; displayAspectWidth and displayAspectHeight must both be given or both be left out.'
  if (config.displayAspectWidth !== undefined && (!(Number(config.displayAspectWidth) > 0) || !(Number(config.displayAspectHeight) > 0))) return 'Invalid display aspect; it must be positive.'
  if (config.description !== undefined) {
    try {
      bytesOf(config.description)
    } catch {
      return "Failed to read the 'description' property from 'VideoDecoderConfig': The provided value is not of type '(ArrayBuffer or ArrayBufferView)'."
    }
  }
  return null
}

function copy(config: VideoDecoderConfig): VideoDecoderConfig {
  const out: VideoDecoderConfig = { codec: String(config.codec) }
  if (config.description !== undefined) out.description = bytesOf(config.description).slice()
  for (const key of ['codedWidth', 'codedHeight', 'displayAspectWidth', 'displayAspectHeight'] as const) {
    if (config[key] !== undefined) out[key] = Number(config[key])
  }
  if (config.colorSpace !== undefined) out.colorSpace = { ...config.colorSpace }
  if (config.hardwareAcceleration !== undefined) out.hardwareAcceleration = config.hardwareAcceleration
  if (config.optimizeForLatency !== undefined) out.optimizeForLatency = Boolean(config.optimizeForLatency)
  if (config.rotation !== undefined) out.rotation = Number(config.rotation)
  if (config.flip !== undefined) out.flip = Boolean(config.flip)
  return out
}

function nativeConfig(config: VideoDecoderConfig): object {
  return {
    kind: 'video-decoder',
    codec: String(config.codec).trim(),
    description: config.description === undefined ? undefined : Array.from(bytesOf(config.description)),
    codedWidth: config.codedWidth,
    codedHeight: config.codedHeight,
    optimizeForLatency: config.optimizeForLatency,
  }
}

export class VideoDecoder extends CodecBase {
  readonly #output: (frame: VideoFrame) => void
  #config: VideoDecoderConfig | null = null
  #needsKey = true

  constructor(init: { output: (frame: VideoFrame) => void; error: (error: DOMException) => void }) {
    if (arguments.length < 1) throw new TypeError("Failed to construct 'VideoDecoder': 1 argument required, but only 0 present.")
    if (typeof init?.output !== 'function') throw new TypeError("Failed to construct 'VideoDecoder': Failed to read the 'output' property: Required member is undefined.")
    super('VideoDecoder', init)
    this.#output = init.output
  }

  get decodeQueueSize(): number {
    return this[QUEUED]
  }

  configure(config: VideoDecoderConfig): void {
    const problem = valid(config, 'configure')
    if (problem) throw new TypeError(problem)
    this[CHECK_OPEN]('configure')
    this.#config = copy(config)
    this.#needsKey = true
    this[OPEN](nativeConfig(this.#config))
  }

  decode(chunk: EncodedVideoChunk): void {
    this[CHECK_CONFIGURED]('decode')
    if (!(chunk instanceof EncodedVideoChunk)) throw new TypeError("Failed to execute 'decode' on 'VideoDecoder': parameter 1 is not of type 'EncodedVideoChunk'.")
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
    this.#config = null
  }

  protected override [FLUSHED](): void {
    this.#needsKey = true
  }

  protected override [OUTPUT](event: CodecEvent): void {
    if (event.type !== 'picture') return
    const config = this.#config
    const aspect = config?.displayAspectWidth && config.displayAspectHeight ? config.displayAspectWidth / config.displayAspectHeight : null
    const frame = new VideoFrame(event.data, {
      format: 'RGBA',
      codedWidth: event.width,
      codedHeight: event.height,
      timestamp: event.timestamp,
      ...(event.duration !== null && event.duration !== undefined && { duration: event.duration }),
      ...(aspect && { displayWidth: Math.round(event.height * aspect), displayHeight: event.height }),
    })
    this.#output(frame)
  }

  static isConfigSupported(config: VideoDecoderConfig): Promise<{ supported: boolean; config: VideoDecoderConfig }> {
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
defineHandlers(VideoDecoder.prototype, ['dequeue'])
tag(VideoDecoder)
