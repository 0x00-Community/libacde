import { bytesOf } from '../../core/encoding'
import { DOMException } from '../../core/exception'
import { defineHandlers } from '../../core/event'
import { tag } from '../../core/host'
import { OffscreenCanvas } from '../../dom/bitmap'
import { VideoFrame, videoFrames } from '../../dom/videoframe'
import type { CodecEvent } from '../../native'
import { EncodedVideoChunk } from './chunks'
import { CodecBase, codecsNative, QUEUED, CHECK_OPEN, CHECK_CONFIGURED, OPEN, ENQUEUE, FLUSH_QUEUE, RESET_CODEC, OUTPUT } from './codec'

type Canvas2D = { width: number; height: number; getContext(kind: '2d'): { drawImage(...args: unknown[]): void; getImageData(x: number, y: number, w: number, h: number): { data: Uint8ClampedArray } } }

export interface VideoEncoderConfig {
  codec: string
  width: number
  height: number
  displayWidth?: number
  displayHeight?: number
  bitrate?: number
  framerate?: number
  hardwareAcceleration?: 'no-preference' | 'prefer-hardware' | 'prefer-software'
  alpha?: 'discard' | 'keep'
  scalabilityMode?: string
  bitrateMode?: 'constant' | 'variable' | 'quantizer'
  latencyMode?: 'quality' | 'realtime'
  contentHint?: string
  avc?: { format?: 'avc' | 'annexb' }
  hevc?: { format?: 'hevc' | 'annexb' }
}

const ENUMS: Partial<Record<keyof VideoEncoderConfig, readonly string[]>> = {
  hardwareAcceleration: ['no-preference', 'prefer-hardware', 'prefer-software'],
  alpha: ['discard', 'keep'],
  bitrateMode: ['constant', 'variable', 'quantizer'],
  latencyMode: ['quality', 'realtime'],
}

const COLOR_SPACE = { fullRange: false, matrix: 'bt709', primaries: 'bt709', transfer: 'iec61966-2-1' } as const

function valid(config: VideoEncoderConfig, method: string): string | null {
  const read = (key: string) => `Failed to execute '${method}' on 'VideoEncoder': Failed to read the '${key}' property from 'VideoEncoderConfig': Required member is undefined.`
  if (config === null || typeof config !== 'object') return `Failed to execute '${method}' on 'VideoEncoder': parameter 1 is not of type 'VideoEncoderConfig'.`
  for (const key of ['codec', 'height', 'width'] as const) if (config[key] === undefined) return read(key)
  for (const [key, values] of Object.entries(ENUMS)) {
    const value = config[key as keyof VideoEncoderConfig]
    if (value !== undefined && !values.includes(String(value))) {
      return `Failed to execute '${method}' on 'VideoEncoder': Failed to read the '${key}' property from 'VideoEncoderConfig': The provided value '${String(value)}' is not a valid enum value.`
    }
  }
  for (const [key, values] of [['avc', ['avc', 'annexb']], ['hevc', ['hevc', 'annexb']]] as const) {
    const format = config[key]?.format
    if (format !== undefined && !(values as readonly string[]).includes(String(format))) {
      return `Failed to execute '${method}' on 'VideoEncoder': Failed to read the 'format' property: The provided value '${String(format)}' is not a valid enum value.`
    }
  }
  if (String(config.codec).trim() === '') return 'Invalid codec; codec is required.'
  if (!(Math.trunc(Number(config.width)) > 0) || !(Math.trunc(Number(config.height)) > 0)) return 'Invalid size; width and height must be greater than zero.'
  if ((config.displayWidth === undefined) !== (config.displayHeight === undefined)) return 'Invalid config; displayWidth and displayHeight must both be given or both be left out.'
  if (config.displayWidth !== undefined && (!(Number(config.displayWidth) > 0) || !(Number(config.displayHeight) > 0))) return 'Invalid display size; it must be greater than zero.'
  if (config.framerate !== undefined && !(Number(config.framerate) > 0)) return 'Invalid framerate; it must be greater than zero.'
  if (config.bitrate !== undefined && !(Number(config.bitrate) > 0)) return 'Invalid bitrate; it must be greater than zero.'
  return null
}

function copy(config: VideoEncoderConfig): VideoEncoderConfig {
  const out: VideoEncoderConfig = {
    alpha: config.alpha ?? 'discard',
    bitrateMode: config.bitrateMode ?? 'variable',
    codec: String(config.codec),
    contentHint: config.contentHint === undefined ? '' : String(config.contentHint),
    hardwareAcceleration: config.hardwareAcceleration ?? 'no-preference',
    height: Math.trunc(Number(config.height)),
    latencyMode: config.latencyMode ?? 'quality',
    width: Math.trunc(Number(config.width)),
  }
  if (config.avc !== undefined) out.avc = { format: config.avc?.format ?? 'avc' }
  if (config.hevc !== undefined) out.hevc = { format: config.hevc?.format ?? 'hevc' }
  if (config.bitrate !== undefined) out.bitrate = Math.trunc(Number(config.bitrate))
  if (config.framerate !== undefined) out.framerate = Number(config.framerate)
  if (config.displayWidth !== undefined) out.displayWidth = Math.trunc(Number(config.displayWidth))
  if (config.displayHeight !== undefined) out.displayHeight = Math.trunc(Number(config.displayHeight))
  if (config.scalabilityMode !== undefined) out.scalabilityMode = String(config.scalabilityMode)
  return Object.fromEntries(Object.entries(out).sort(([a], [b]) => a.localeCompare(b))) as unknown as VideoEncoderConfig
}

function nativeConfig(config: VideoEncoderConfig): object | null {
  if (config.alpha === 'keep' || config.bitrateMode === 'quantizer') return null
  if (config.scalabilityMode !== undefined && config.scalabilityMode !== 'L1T1') return null
  if (config.bitrateMode === 'constant' && config.bitrate === undefined) return null
  return {
    kind: 'video-encoder',
    codec: String(config.codec).trim(),
    width: config.width,
    height: config.height,
    bitrate: config.bitrate,
    bitrateMode: config.bitrateMode,
    framerate: config.framerate,
    latencyMode: config.latencyMode,
    avcFormat: config.avc?.format,
    hevcFormat: config.hevc?.format,
  }
}

function supportedNatively(config: VideoEncoderConfig): boolean {
  const native = nativeConfig(config)
  if (!native) return false
  try {
    return codecsNative().supported(native)
  } catch (error) {
    if (error instanceof DOMException) return false
    throw error
  }
}

export class VideoEncoder extends CodecBase {
  readonly #output: (chunk: EncodedVideoChunk, metadata: object) => void
  #config: VideoEncoderConfig | null = null
  #scaler: Canvas2D | null = null

  constructor(init: { output: (chunk: EncodedVideoChunk, metadata: object) => void; error: (error: DOMException) => void }) {
    if (arguments.length < 1) throw new TypeError("Failed to construct 'VideoEncoder': 1 argument required, but only 0 present.")
    if (typeof init?.output !== 'function') throw new TypeError("Failed to construct 'VideoEncoder': Failed to read the 'output' property: Required member is undefined.")
    super('VideoEncoder', init)
    this.#output = init.output
  }

  get encodeQueueSize(): number {
    return this[QUEUED]
  }

  configure(config: VideoEncoderConfig): void {
    const problem = valid(config, 'configure')
    if (problem) throw new TypeError(problem)
    this[CHECK_OPEN]('configure')
    const copied = copy(config)
    this.#config = copied
    this[OPEN](nativeConfig(copied))
  }

  encode(frame: VideoFrame, options: { keyFrame?: boolean } = {}): void {
    if (!(frame instanceof VideoFrame)) throw new TypeError("Failed to execute 'encode' on 'VideoEncoder': parameter 1 is not of type 'VideoFrame'.")
    const pixels = videoFrames.rgba(frame)
    if (!pixels) throw new TypeError("Failed to execute 'encode' on 'VideoEncoder': Cannot encode closed frame.")
    this[CHECK_CONFIGURED]('encode')
    const config = this.#config!
    const rgba = pixels.width === config.width && pixels.height === config.height ? new Uint8Array(pixels.data.buffer, pixels.data.byteOffset, pixels.data.byteLength) : this.#scaled(frame, config)
    const key = Boolean(options?.keyFrame)
    const { timestamp, duration } = frame
    this[ENQUEUE]((codecs, id) => codecs.encodeVideo(id, rgba, config.width, config.height, timestamp, duration ?? undefined, key))
  }

  #scaled(frame: VideoFrame, config: VideoEncoderConfig): Uint8Array {
    if (!this.#scaler) this.#scaler = new OffscreenCanvas(config.width, config.height) as unknown as Canvas2D
    const canvas = this.#scaler
    canvas.width = config.width
    canvas.height = config.height
    const context = canvas.getContext('2d')
    context.drawImage(frame, 0, 0, config.width, config.height)
    const data = context.getImageData(0, 0, config.width, config.height).data
    return new Uint8Array(data.buffer, data.byteOffset, data.byteLength)
  }

  flush(): Promise<void> {
    return this[FLUSH_QUEUE]()
  }

  reset(): void {
    this[RESET_CODEC]()
  }

  protected override [OUTPUT](event: CodecEvent): void {
    if (event.type !== 'chunk') return
    const chunk = new EncodedVideoChunk({ type: event.key ? 'key' : 'delta', timestamp: event.timestamp, ...(event.duration !== null && { duration: event.duration }), data: event.data })
    const config = this.#config!
    const metadata: Record<string, unknown> = {}
    if (event.codedWidth !== null && event.codedHeight !== null) {
      const decoderConfig: Record<string, unknown> = {
        codec: config.codec,
        codedHeight: event.codedHeight,
        codedWidth: event.codedWidth,
        colorSpace: { ...COLOR_SPACE },
        flip: false,
        hardwareAcceleration: config.hardwareAcceleration,
        rotation: 0,
      }
      if (event.description) decoderConfig.description = new Uint8Array(event.description).buffer
      if (config.displayWidth !== undefined) {
        decoderConfig.displayAspectWidth = config.displayWidth
        decoderConfig.displayAspectHeight = config.displayHeight
      }
      metadata.decoderConfig = Object.fromEntries(Object.entries(decoderConfig).sort(([a], [b]) => a.localeCompare(b)))
    }
    this.#output(chunk, metadata)
  }

  static isConfigSupported(config: VideoEncoderConfig): Promise<{ supported: boolean; config: VideoEncoderConfig }> {
    const problem = valid(config, 'isConfigSupported')
    if (problem) return Promise.reject(new TypeError(problem))
    const copied = copy(config)
    return Promise.resolve({ supported: supportedNatively(copied), config: copied })
  }
}
defineHandlers(VideoEncoder.prototype, ['dequeue'])
tag(VideoEncoder)
