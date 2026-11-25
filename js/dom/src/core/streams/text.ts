import { TextDecoder, TextEncoder } from '../encoding'
import { getters, tag } from '../host'
import type { ReadableStream, WritableStream } from './base'
import { TransformStream } from './transform'

export class TextDecoderStream {
  readonly readable: ReadableStream<string>
  readonly writable: WritableStream<ArrayBuffer | ArrayBufferView>
  readonly #decoder: TextDecoder

  constructor(label = 'utf-8', options?: { fatal?: boolean; ignoreBOM?: boolean }) {
    const decoder = new TextDecoder(label, options)
    this.#decoder = decoder
    const t = new TransformStream<ArrayBuffer | ArrayBufferView, string>({
      transform(chunk, controller) {
        const text = decoder.decode(chunk, { stream: true })
        if (text) controller.enqueue(text)
      },
      flush(controller) {
        const text = decoder.decode()
        if (text) controller.enqueue(text)
      },
    })
    this.readable = t.readable
    this.writable = t.writable
  }

  get encoding(): string {
    return this.#decoder.encoding
  }
  get fatal(): boolean {
    return this.#decoder.fatal
  }
  get ignoreBOM(): boolean {
    return this.#decoder.ignoreBOM
  }
}
tag(TextDecoderStream)

export class TextEncoderStream {
  readonly readable: ReadableStream<Uint8Array>
  readonly writable: WritableStream<string>

  constructor() {
    const encoder = new TextEncoder()
    let lead = ''
    const t = new TransformStream<string, Uint8Array>({
      transform(chunk, controller) {
        let text = lead + String(chunk)
        lead = ''
        const last = text.charCodeAt(text.length - 1)
        if (last >= 0xd800 && last <= 0xdbff) {
          lead = text.slice(-1)
          text = text.slice(0, -1)
        }
        if (text) controller.enqueue(encoder.encode(text))
      },
      flush(controller) {
        if (lead) controller.enqueue(encoder.encode('\uFFFD'))
      },
    })
    this.readable = t.readable
    this.writable = t.writable
  }
}
getters(TextEncoderStream.prototype, { encoding: 'utf-8' })
tag(TextEncoderStream)
