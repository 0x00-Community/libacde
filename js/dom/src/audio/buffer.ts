import { DOMException } from '../core/exception'
import { tag } from '../core/host'
import { native, newId, releasedBuffers, UPLOAD } from './shared'

export class AudioBuffer {
  readonly #length: number
  readonly #rate: number
  readonly #count: number
  #native = 0
  #channels: Float32Array[] | null = null

  constructor(options: { length: number; sampleRate: number; numberOfChannels?: number }, decoded?: unknown) {
    const length = Math.trunc(Number(options?.length))
    const rate = Number(options?.sampleRate)
    const count = Math.trunc(Number(options?.numberOfChannels ?? 1))
    if (!(length > 0)) throw new DOMException(`Failed to construct 'AudioBuffer': The number of frames provided (${options?.length}) is less than ` +
        `or equal to the minimum bound (0).`, 'NotSupportedError')
    if (!(rate >= 3000 && rate <= 768000)) throw new DOMException(`Failed to construct 'AudioBuffer': The sample rate provided ` +
        `(${options?.sampleRate}) is outside the range [3000, 768000].`, 'NotSupportedError')
    if (!(count >= 1 && count <= 32)) throw new DOMException(`Failed to construct 'AudioBuffer': The number of channels provided ` +
        `(${options?.numberOfChannels}) is outside the range [1, 32].`, 'NotSupportedError')
    this.#length = length
    this.#rate = rate
    this.#count = count
    if (typeof decoded === 'number' && decoded > 0) {
      this.#native = decoded
      releasedBuffers.register(this, decoded)
    }
  }

  get length(): number {
    return this.#length
  }
  get sampleRate(): number {
    return this.#rate
  }
  get duration(): number {
    return this.#length / this.#rate
  }
  get numberOfChannels(): number {
    return this.#count
  }

  #data(): Float32Array[] {
    if (!this.#channels) {
      const copied = this.#native && native ? native.channelData(this.#native) : []
      this.#channels = Array.from({ length: this.#count }, (_, i) => copied[i] ?? new Float32Array(this.#length))
    }
    return this.#channels
  }

  #channel(what: string, channel: number): Float32Array {
    const c = Math.trunc(Number(channel))
    if (!(c >= 0 && c < this.#count)) throw new DOMException(`Failed to execute '${what}' on 'AudioBuffer': The channel index provided (${channel}) ` +
        `is outside the range [0, ${this.#count - 1}].`, 'IndexSizeError')
    return this.#data()[c]!
  }

  getChannelData(channel: number): Float32Array {
    return this.#channel('getChannelData', channel)
  }

  copyFromChannel(destination: Float32Array, channelNumber: number, bufferOffset = 0): void {
    const source = this.#channel('copyFromChannel', channelNumber)
    const offset = Math.max(0, Math.trunc(bufferOffset))
    if (offset >= source.length) return
    destination.set(source.subarray(offset, offset + destination.length))
  }

  copyToChannel(source: Float32Array, channelNumber: number, bufferOffset = 0): void {
    const target = this.#channel('copyToChannel', channelNumber)
    const offset = Math.max(0, Math.trunc(bufferOffset))
    if (offset >= target.length) return
    target.set(source.subarray(0, target.length - offset), offset)
  }

  [UPLOAD](): number {
    if (!native) return 0
    if (!this.#native) {
      this.#native = newId()
      releasedBuffers.register(this, this.#native)
    }
    if (this.#channels) native.createBuffer(this.#native, this.#rate, this.#channels)
    return this.#native
  }
}
tag(AudioBuffer)
