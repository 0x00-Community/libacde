import { bytesOf } from '../../core/encoding'
import { serializable } from '../../core/clone'
import { tag } from '../../core/host'

type ChunkType = 'key' | 'delta'

interface ChunkInit {
  type: ChunkType
  timestamp: number
  duration?: number
  data: ArrayBuffer | ArrayBufferView
  transfer?: ArrayBuffer[]
}

export function wholeNumber(what: string, name: string, value: unknown, unsigned = false): number {
  const n = Number(value)
  if (!Number.isFinite(n)) throw new TypeError(`Failed to construct '${what}': Failed to read the '${name}' property: Value is not of type 'long long'.`)
  const whole = Math.trunc(n)
  if (unsigned && whole < 0) throw new TypeError(`Failed to construct '${what}': Failed to read the '${name}' property: Value is outside the 'unsigned long long' value range.`)
  return whole
}

// eslint-disable-next-line prefer-const
let readBytes: (chunk: EncodedChunk) => Uint8Array

abstract class EncodedChunk {
  readonly #type: ChunkType
  readonly #timestamp: number
  readonly #duration: number | null
  readonly #data: Uint8Array

  constructor(what: string, init: ChunkInit) {
    if (init === null || typeof init !== 'object') throw new TypeError(`Failed to construct '${what}': parameter 1 is not of type '${what}Init'.`)
    const type = String(init.type)
    if (type !== 'key' && type !== 'delta') {
      throw new TypeError(`Failed to construct '${what}': Failed to read the 'type' property: The provided value '${type}' is not a valid enum value of type EncodedVideoChunkType.`)
    }
    if (init.timestamp === undefined) throw new TypeError(`Failed to construct '${what}': Failed to read the 'timestamp' property: Required member is undefined.`)
    if (init.data === undefined) throw new TypeError(`Failed to construct '${what}': Failed to read the 'data' property: Required member is undefined.`)
    this.#type = type
    this.#timestamp = wholeNumber(what, 'timestamp', init.timestamp)
    this.#duration = init.duration === undefined ? null : wholeNumber(what, 'duration', init.duration, true)
    this.#data = bytesOf(init.data).slice()
  }

  get type(): ChunkType {
    return this.#type
  }

  get timestamp(): number {
    return this.#timestamp
  }

  get duration(): number | null {
    return this.#duration
  }

  get byteLength(): number {
    return this.#data.byteLength
  }

  copyTo(destination: ArrayBuffer | ArrayBufferView): void {
    const into = bytesOf(destination)
    if (into.byteLength < this.#data.byteLength) {
      throw new TypeError(`Failed to execute 'copyTo' on '${this.constructor.name}': The provided buffer (${into.byteLength} bytes) is too small (${this.#data.byteLength} bytes).`)
    }
    into.set(this.#data)
  }

  static {
    readBytes = (chunk) => chunk.#data
  }
}

function revive(make: (init: ChunkInit) => object): (payload: readonly unknown[]) => object {
  return ([type, timestamp, duration, data]) =>
    make({ type: type as ChunkType, timestamp: timestamp as number, ...(duration !== null && { duration: duration as number }), data: data as Uint8Array })
}

export class EncodedVideoChunk extends EncodedChunk {
  constructor(init: ChunkInit) {
    if (arguments.length < 1) throw new TypeError("Failed to construct 'EncodedVideoChunk': 1 argument required, but only 0 present.")
    super('EncodedVideoChunk', init)
  }
}
tag(EncodedVideoChunk)
serializable(EncodedVideoChunk, 'EncodedVideoChunk', (c) => [c.type, c.timestamp, c.duration, readBytes(c).slice()], revive((init) => new EncodedVideoChunk(init)), { storable: false })

export class EncodedAudioChunk extends EncodedChunk {
  constructor(init: ChunkInit) {
    if (arguments.length < 1) throw new TypeError("Failed to construct 'EncodedAudioChunk': 1 argument required, but only 0 present.")
    super('EncodedAudioChunk', init)
  }
}
tag(EncodedAudioChunk)
serializable(EncodedAudioChunk, 'EncodedAudioChunk', (c) => [c.type, c.timestamp, c.duration, readBytes(c).slice()], revive((init) => new EncodedAudioChunk(init)), { storable: false })

export const chunkBytes = (chunk: EncodedVideoChunk | EncodedAudioChunk): Uint8Array => readBytes(chunk)
