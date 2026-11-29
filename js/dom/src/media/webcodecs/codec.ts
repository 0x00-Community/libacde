import { DOMException } from '../../core/exception'
import { Event, EventTarget, fire } from '../../core/event'
import { host, report } from '../../core/host'
import type { CodecEvent, CodecsNative } from '../../native'

export type CodecState = 'unconfigured' | 'configured' | 'closed'

let native: CodecsNative | null = null

export function setCodecsNative(given: CodecsNative): void {
  native = given
}

export function codecsNative(): CodecsNative {
  if (!native) throw new DOMException('WebCodecs is not available here.', 'NotSupportedError')
  return native
}

export abstract class CodecBase extends EventTarget {
  #state: CodecState = 'unconfigured'
  #queue = 0
  #id = 0
  #flushes = new Map<number, { resolve: () => void; reject: (e: unknown) => void }>()
  #nextFlush = 1
  readonly #error: (error: DOMException) => void
  readonly #what: string

  protected constructor(what: string, init: { error?: unknown }) {
    super()
    this.#what = what
    if (typeof init?.error !== 'function') throw new TypeError(`Failed to construct '${what}': Failed to read the 'error' property: Required member is undefined.`)
    this.#error = init.error as (error: DOMException) => void
  }

  get state(): CodecState {
    return this.#state
  }

  protected get queued(): number {
    return this.#queue
  }

  protected fail(method: string, message: string, name = 'InvalidStateError'): DOMException {
    return new DOMException(`Failed to execute '${method}' on '${this.#what}': ${message}`, name)
  }

  protected checkOpen(method: string): void {
    if (this.#state === 'closed') throw this.fail(method, 'Cannot call \'' + method + '\' on a closed codec.')
  }

  protected checkConfigured(method: string): void {
    if (this.#state !== 'configured') throw this.fail(method, `Cannot call '${method}' on ${this.#state === 'closed' ? 'a closed' : 'an unconfigured'} codec.`)
  }

  protected open(config: object | null): void {
    this.#stop()
    this.#state = 'configured'
    const codecs = codecsNative()
    if (!config || !codecs.supported(config)) {
      host.queueMicrotask(() => this.#close(new DOMException('Unsupported configuration.', 'NotSupportedError')))
      return
    }
    let id = 0
    id = codecs.open(config, (event) => {
      if (id === this.#id) this.#event(event)
    })
    this.#id = id
  }

  protected enqueue(send: (codecs: CodecsNative, id: number) => boolean): void {
    this.#queue++
    if (!this.#id) return
    if (!send(codecsNative(), this.#id)) this.#close(new DOMException('The codec stopped.', 'EncodingError'))
  }

  protected flushQueue(): Promise<void> {
    if (this.#state !== 'configured') return Promise.reject(this.fail('flush', `Cannot call 'flush' on ${this.#state === 'closed' ? 'a closed' : 'an unconfigured'} codec.`))
    const id = this.#nextFlush++
    return new Promise<void>((resolve, reject) => {
      this.#flushes.set(id, { resolve, reject })
      if (!this.#id || !codecsNative().flush(this.#id, id)) {
        if (!this.#id) return
        this.#close(new DOMException('The codec stopped.', 'EncodingError'))
      }
    })
  }

  protected resetCodec(): void {
    this.checkOpen('reset')
    this.#stop()
    this.#state = 'unconfigured'
  }

  close(): void {
    this.checkOpen('close')
    this.#stop()
    this.#state = 'closed'
  }

  protected abstract output(event: CodecEvent): void

  protected flushed(): void {}

  #event(event: CodecEvent): void {
    switch (event.type) {
      case 'taken':
        if (this.#queue > 0) this.#queue--
        this.#dequeued()
        return
      case 'flushed': {
        const waiting = this.#flushes.get(event.id)
        this.#flushes.delete(event.id)
        if (event.error) return this.#close(new DOMException(event.error, 'EncodingError'))
        this.flushed()
        waiting?.resolve()
        return
      }
      case 'error':
        return this.#close(new DOMException(event.message, 'EncodingError'))
      default:
        try {
          this.output(event)
        } catch (error) {
          report(error)
        }
    }
  }

  #dequeued(): void {
    if (this.#dequeuePending) return
    this.#dequeuePending = true
    host.queueMicrotask(() => {
      this.#dequeuePending = false
      fire(this, new Event('dequeue'))
    })
  }

  #dequeuePending = false

  #stop(reason: DOMException = new DOMException('Aborted due to close() or reset().', 'AbortError')): void {
    if (this.#id) codecsNative().close(this.#id)
    this.#id = 0
    const hadQueue = this.#queue > 0
    this.#queue = 0
    for (const { reject } of this.#flushes.values()) reject(reason)
    this.#flushes.clear()
    if (hadQueue) this.#dequeued()
  }

  #close(error: DOMException): void {
    if (this.#state === 'closed') return
    this.#stop(error)
    this.#state = 'closed'
    this.#error(error)
  }
}
