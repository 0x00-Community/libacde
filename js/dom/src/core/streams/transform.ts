import { illegal, KEY, tag } from '../host'
import { ReadableStream, type ReadableStreamDefaultController, type Strategy, WritableStream, type WritableStreamDefaultController } from './base'

interface Transformer<I, O> {
  start?(controller: TransformStreamDefaultController<O>): unknown
  transform?(chunk: I, controller: TransformStreamDefaultController<O>): unknown
  flush?(controller: TransformStreamDefaultController<O>): unknown
  cancel?(reason: unknown): unknown
}

export class TransformStreamDefaultController<O = unknown> {
  readonly #readable: ReadableStreamDefaultController<O>
  readonly #writable: () => WritableStreamDefaultController

  constructor(token: unknown, readable: ReadableStreamDefaultController<O>, writable: () => WritableStreamDefaultController) {
    illegal(token)
    this.#readable = readable
    this.#writable = writable
  }

  get desiredSize(): number | null {
    return this.#readable.desiredSize
  }

  enqueue(chunk: O): void {
    this.#readable.enqueue(chunk)
  }

  error(reason?: unknown): void {
    this.#readable.error(reason)
    this.#writable().error(reason)
  }

  terminate(): void {
    try {
      this.#readable.close()
    } catch {
    }
    this.#writable().error(new TypeError('The transform stream was terminated'))
  }
}
tag(TransformStreamDefaultController)

function isThenable(value: unknown): value is PromiseLike<unknown> {
  return (typeof value === 'object' || typeof value === 'function') && value !== null && typeof (value as PromiseLike<unknown>).then === 'function'
}

export class TransformStream<I = unknown, O = unknown> {
  readonly readable: ReadableStream<O>
  readonly writable: WritableStream<I>

  constructor(transformer: Transformer<I, O> | null = null, writableStrategy?: Strategy<I>, readableStrategy?: Strategy<O>) {
    const t = transformer ?? {}
    let rc!: ReadableStreamDefaultController<O>
    let wc!: WritableStreamDefaultController
    this.readable = new ReadableStream<O>({
      start: (c) => {
        rc = c
      },
      cancel: (reason) => {
        wc.error(reason)
        return t.cancel?.call(t, reason)
      },
    }, readableStrategy ?? { highWaterMark: 0 })
    const tc = new TransformStreamDefaultController<O>(KEY, rc, () => wc)
    const failed = (reason: unknown): never => {
      try {
        rc.error(reason)
      } catch {
      }
      throw reason
    }
    const guarded = (run: () => unknown): unknown => {
      try {
        const result = run()
        return isThenable(result) ? Promise.resolve(result).catch(failed) : result
      } catch (reason) {
        return failed(reason)
      }
    }
    this.writable = new WritableStream<I>({
      start: (c) => {
        wc = c
        return t.start?.call(t, tc)
      },
      write: (chunk) => guarded(() => (t.transform ? t.transform.call(t, chunk, tc) : tc.enqueue(chunk as unknown as O))),
      close: async () => {
        await guarded(() => t.flush?.call(t, tc))
        try {
          rc.close()
        } catch {
        }
      },
      abort: (reason) => {
        rc.error(reason)
        return t.cancel?.call(t, reason)
      },
    }, writableStrategy ?? { highWaterMark: 1 })
  }
}
tag(TransformStream)
