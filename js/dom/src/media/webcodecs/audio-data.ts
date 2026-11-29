import { serializable } from '../../core/clone'
import { bytesOf } from '../../core/encoding'
import { transferable } from '../../core/message'
import { DOMException } from '../../core/exception'
import { tag } from '../../core/host'
import { wholeNumber } from './chunks'

export type AudioSampleFormat = 'u8' | 's16' | 's32' | 'f32' | 'u8-planar' | 's16-planar' | 's32-planar' | 'f32-planar'

const FORMATS: readonly AudioSampleFormat[] = ['u8', 's16', 's32', 'f32', 'u8-planar', 's16-planar', 's32-planar', 'f32-planar']

interface AudioDataInit {
  format: AudioSampleFormat
  sampleRate: number
  numberOfFrames: number
  numberOfChannels: number
  timestamp: number
  data: ArrayBuffer | ArrayBufferView
  transfer?: ArrayBuffer[]
}

interface AudioDataCopyToOptions {
  planeIndex: number
  frameOffset?: number
  frameCount?: number
  format?: AudioSampleFormat
}

interface Samples {
  format: AudioSampleFormat
  sampleRate: number
  frames: number
  channels: number
  bytes: Uint8Array
}

const planar = (format: AudioSampleFormat) => format.endsWith('-planar')
const base = (format: AudioSampleFormat) => format.replace('-planar', '') as 'u8' | 's16' | 's32' | 'f32'
const sampleBytes = (format: AudioSampleFormat) => ({ u8: 1, s16: 2, s32: 4, f32: 4 })[base(format)]

function formatOf(value: unknown, what: string): AudioSampleFormat {
  const format = String(value) as AudioSampleFormat
  if (!FORMATS.includes(format)) {
    throw new TypeError(`${what}: The provided value '${format}' is not a valid enum value of type AudioSampleFormat.`)
  }
  return format
}

function reader(samples: Samples): (channel: number, frame: number) => number {
  const { format, frames, channels, bytes } = samples
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const size = sampleBytes(format)
  const at = planar(format) ? (c: number, f: number) => (c * frames + f) * size : (c: number, f: number) => (f * channels + c) * size
  switch (base(format)) {
    case 'u8':
      return (c, f) => {
        const v = view.getUint8(at(c, f)) - 128
        return Math.fround(v < 0 ? v / 128 : v / 127)
      }
    case 's16':
      return (c, f) => {
        const v = view.getInt16(at(c, f), true)
        return Math.fround(v < 0 ? v / 32768 : v / 32767)
      }
    case 's32':
      return (c, f) => {
        const v = view.getInt32(at(c, f), true)
        return Math.fround(v < 0 ? v / 2147483648 : v / 2147483647)
      }
    case 'f32':
      return (c, f) => view.getFloat32(at(c, f), true)
  }
}

function writer(format: AudioSampleFormat, into: Uint8Array): (index: number, value: number) => void {
  const view = new DataView(into.buffer, into.byteOffset, into.byteLength)
  const clamp = (v: number) => Math.min(1, Math.max(-1, v))
  const scaled = (v: number, negative: number, positive: number, offset = 0) =>
    Math.min(positive + offset, Math.trunc(Math.fround(v < 0 ? v * negative : v * positive) + offset))
  switch (base(format)) {
    case 'u8':
      return (i, v) => view.setUint8(i, scaled(clamp(v), 128, 127, 128))
    case 's16':
      return (i, v) => view.setInt16(i * 2, scaled(clamp(v), 32768, 32767), true)
    case 's32':
      return (i, v) => view.setInt32(i * 4, scaled(clamp(v), 2147483648, 2147483647), true)
    case 'f32':
      return (i, v) => view.setFloat32(i * 4, v, true)
  }
}

const PRIVATE = Object.freeze({})
let making: { samples: Samples; timestamp: number } | null = null
let samplesOf: (data: AudioData) => Samples | null

function fromNative(samples: Samples, timestamp: number): AudioData {
  making = { samples, timestamp }
  return new AudioData(PRIVATE as never)
}

export class AudioData {
  #samples: Samples | null
  readonly #timestamp: number

  constructor(init: AudioDataInit) {
    if (arguments.length < 1) throw new TypeError("Failed to construct 'AudioData': 1 argument required, but only 0 present.")
    const what = "Failed to construct 'AudioData'"
    if (init === null || typeof init !== 'object') throw new TypeError(`${what}: parameter 1 is not of type 'AudioDataInit'.`)
    if ((init as unknown) === PRIVATE && making) {
      this.#samples = making.samples
      this.#timestamp = making.timestamp
      making = null
      return
    }
    for (const key of ['format', 'sampleRate', 'numberOfFrames', 'numberOfChannels', 'timestamp', 'data'] as const) {
      if (init[key] === undefined) throw new TypeError(`${what}: Failed to read the '${key}' property from 'AudioDataInit': Required member is undefined.`)
    }
    const format = formatOf(init.format, `${what}: Failed to read the 'format' property from 'AudioDataInit'`)
    const sampleRate = Math.fround(Number(init.sampleRate))
    if (!Number.isFinite(sampleRate)) throw new TypeError(`${what}: Failed to read the 'sampleRate' property from 'AudioDataInit': The provided float value is non-finite.`)
    const frames = Math.trunc(Number(init.numberOfFrames))
    const channels = Math.trunc(Number(init.numberOfChannels))
    if (!(sampleRate > 0)) throw new TypeError(`${what}: sampleRate must be greater than zero.`)
    if (!(frames > 0)) throw new TypeError(`${what}: numberOfFrames must be greater than zero.`)
    if (!(channels > 0)) throw new TypeError(`${what}: numberOfChannels must be greater than zero.`)
    let bytes: Uint8Array
    try {
      bytes = bytesOf(init.data)
    } catch {
      throw new TypeError(`${what}: Failed to read the 'data' property from 'AudioDataInit': The provided value is not of type '(ArrayBuffer or ArrayBufferView)'.`)
    }
    const needed = frames * channels * sampleBytes(format)
    if (bytes.byteLength < needed) throw new TypeError(`${what}: data is too small: needs ${needed} bytes, received ${bytes.byteLength}.`)
    const transfer = Array.from(init.transfer ?? [])
    for (const [i, buffer] of transfer.entries()) {
      if (!(buffer instanceof ArrayBuffer)) throw new TypeError(`${what}: Failed to read the 'transfer' property from 'AudioDataInit': The provided value is not of type 'ArrayBuffer'.`)
      if (transfer.indexOf(buffer) !== i) throw new DOMException(`${what}: Duplicate ArrayBuffer in transfer.`, 'DataCloneError')
      if ((buffer as { detached?: boolean }).detached) throw new DOMException(`${what}: An ArrayBuffer in transfer is detached.`, 'DataCloneError')
    }
    this.#timestamp = wholeNumber('AudioData', 'timestamp', init.timestamp)
    this.#samples = { format, sampleRate, frames, channels, bytes: bytes.slice(0, needed) }
    for (const buffer of transfer) (buffer as ArrayBuffer & { transfer(): ArrayBuffer }).transfer()
  }

  get format(): AudioSampleFormat | null {
    return this.#samples?.format ?? null
  }

  get sampleRate(): number {
    return this.#samples?.sampleRate ?? 0
  }

  get numberOfFrames(): number {
    return this.#samples?.frames ?? 0
  }

  get numberOfChannels(): number {
    return this.#samples?.channels ?? 0
  }

  get duration(): number {
    const s = this.#samples
    return s ? Math.trunc((s.frames * 1_000_000) / s.sampleRate) : 0
  }

  get timestamp(): number {
    return this.#timestamp
  }

  allocationSize(options: AudioDataCopyToOptions): number {
    const { count, format } = this.#copyShape('allocationSize', options)
    return count * sampleBytes(format)
  }

  copyTo(destination: ArrayBuffer | ArrayBufferView, options: AudioDataCopyToOptions): void {
    const { count, format, plane, offset, frames } = this.#copyShape('copyTo', options)
    let into: Uint8Array
    try {
      into = bytesOf(destination)
    } catch {
      throw new TypeError("Failed to execute 'copyTo' on 'AudioData': parameter 1 is not of type '(ArrayBuffer or ArrayBufferView)'.")
    }
    const size = count * sampleBytes(format)
    if (into.byteLength < size) throw new RangeError(`Failed to execute 'copyTo' on 'AudioData': destination is not large enough. Needs ${size} bytes.`)
    const s = this.#samples!
    if (format === s.format && (planar(format) || offset === 0)) {
      const width = sampleBytes(format)
      const start = planar(format) ? (plane * s.frames + offset) * width : offset * s.channels * width
      into.set(s.bytes.subarray(start, start + size))
      return
    }
    if (base(format) === base(s.format)) {
      const width = sampleBytes(format)
      const from = planar(s.format) ? (c: number, f: number) => (c * s.frames + f) * width : (c: number, f: number) => (f * s.channels + c) * width
      const put = (index: number, c: number, f: number) => into.set(s.bytes.subarray(from(c, f), from(c, f) + width), index * width)
      if (planar(format)) {
        for (let f = 0; f < frames; f++) put(f, plane, offset + f)
      } else {
        for (let f = 0; f < frames; f++) for (let c = 0; c < s.channels; c++) put(f * s.channels + c, c, offset + f)
      }
      return
    }
    const read = reader(s)
    const write = writer(format, into)
    if (planar(format)) {
      for (let f = 0; f < frames; f++) write(f, read(plane, offset + f))
    } else {
      for (let f = 0; f < frames; f++) for (let c = 0; c < s.channels; c++) write(f * s.channels + c, read(c, offset + f))
    }
  }

  clone(): AudioData {
    const s = this.#samples
    if (!s) throw new DOMException("Failed to execute 'clone' on 'AudioData': Cannot clone closed AudioData.", 'InvalidStateError')
    return fromNative(s, this.#timestamp)
  }

  close(): void {
    this.#samples = null
  }

  static {
    samplesOf = (data) => data.#samples
  }

  #copyShape(method: string, options: AudioDataCopyToOptions): { count: number; format: AudioSampleFormat; plane: number; offset: number; frames: number } {
    const s = this.#samples
    if (!s) throw new DOMException(`Failed to execute '${method}' on 'AudioData': AudioData is closed.`, 'InvalidStateError')
    if (options === null || typeof options !== 'object') throw new TypeError(`Failed to execute '${method}' on 'AudioData': parameter 1 is not of type 'AudioDataCopyToOptions'.`)
    if (options.planeIndex === undefined) {
      throw new TypeError(`Failed to execute '${method}' on 'AudioData': Failed to read the 'planeIndex' property from 'AudioDataCopyToOptions': Required member is undefined.`)
    }
    const format = options.format === undefined ? s.format : formatOf(options.format, `Failed to execute '${method}' on 'AudioData'`)
    const plane = Math.trunc(Number(options.planeIndex))
    const planes = planar(format) ? s.channels : 1
    if (!(plane >= 0 && plane < planes)) throw new RangeError(`Failed to execute '${method}' on 'AudioData': Invalid planeIndex.`)
    const offset = options.frameOffset === undefined ? 0 : Math.trunc(Number(options.frameOffset))
    if (!(offset >= 0 && offset < s.frames)) throw new RangeError(`Failed to execute '${method}' on 'AudioData': frameOffset is out of range.`)
    const frames = options.frameCount === undefined ? s.frames - offset : Math.trunc(Number(options.frameCount))
    if (!(frames >= 0 && frames <= s.frames - offset)) throw new RangeError(`Failed to execute '${method}' on 'AudioData': frameCount is out of range.`)
    return { count: frames * (planar(format) ? 1 : s.channels), format, plane, offset, frames }
  }
}
tag(AudioData)

function opened(data: AudioData): Samples {
  const s = samplesOf(data)
  if (!s) throw new DOMException('An AudioData could not be cloned because it was closed.', 'DataCloneError')
  return s
}

serializable(
  AudioData,
  'AudioData',
  (data) => {
    const s = opened(data)
    return [s.format, s.sampleRate, s.frames, s.channels, data.timestamp, s.bytes.slice()]
  },
  ([format, sampleRate, numberOfFrames, numberOfChannels, timestamp, data]) =>
    new AudioData({
      format: format as AudioSampleFormat,
      sampleRate: sampleRate as number,
      numberOfFrames: numberOfFrames as number,
      numberOfChannels: numberOfChannels as number,
      timestamp: timestamp as number,
      data: data as Uint8Array,
    }),
  { storable: false },
)
transferable(AudioData, { check: opened, detach: (data) => data.close() })

export function audioData(planarF32: Float32Array, sampleRate: number, channels: number, frames: number, timestamp: number): AudioData {
  const bytes = new Uint8Array(planarF32.buffer, planarF32.byteOffset, planarF32.byteLength)
  return fromNative({ format: 'f32-planar', sampleRate, frames, channels, bytes }, timestamp)
}

export function audioSamples(data: AudioData): Float32Array {
  const out = new Float32Array(data.numberOfFrames * data.numberOfChannels)
  for (let c = 0; c < data.numberOfChannels; c++) {
    data.copyTo(out.subarray(c * data.numberOfFrames, (c + 1) * data.numberOfFrames), { planeIndex: c, format: 'f32-planar' })
  }
  return out
}
