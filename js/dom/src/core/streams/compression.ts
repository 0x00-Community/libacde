import { host, tag } from '../host'
import type { ReadableStream, WritableStream } from './base'
import { TransformStream } from './transform'

type Chunk = ArrayBuffer | ArrayBufferView

const FORMATS = new Set(['deflate', 'deflate-raw', 'gzip'])

function coder(kind: string, format: unknown, compress: boolean): TransformStream<Chunk, Uint8Array> {
  const name = String(format)
  if (!FORMATS.has(name)) throw new TypeError(`Failed to construct '${kind}': Unsupported compression format: '${name}'`)
  const native = host.compression
  const id = native.open(name, compress)
  return new TransformStream<Chunk, Uint8Array>({
    transform(chunk, controller) {
      const out = native.push(id, chunk)
      if (out.byteLength) controller.enqueue(out)
    },
    flush(controller) {
      const out = native.finish(id)
      if (out.byteLength) controller.enqueue(out)
    },
    cancel() {
      native.close(id)
    },
  })
}

export class CompressionStream {
  readonly readable: ReadableStream<Uint8Array>
  readonly writable: WritableStream<Chunk>

  constructor(format: string) {
    const t = coder('CompressionStream', format, true)
    this.readable = t.readable
    this.writable = t.writable
  }
}
tag(CompressionStream)

export class DecompressionStream {
  readonly readable: ReadableStream<Uint8Array>
  readonly writable: WritableStream<Chunk>

  constructor(format: string) {
    const t = coder('DecompressionStream', format, false)
    this.readable = t.readable
    this.writable = t.writable
  }
}
tag(DecompressionStream)
