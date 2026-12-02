import { serializable } from './clone'
import { defineHandlers, Event, EventTarget, fire, MessageEvent } from './event'
import { DOMException } from './exception'
import { host, illegal, KEY, report, tag } from './host'

export function cloneFailure(error: unknown): unknown {
  const message = (error as Error | null)?.message
  if (error instanceof Error && !(error instanceof DOMException) && typeof message === 'string' && message.startsWith('DataCloneError: ')) {
    return new DOMException(message.slice('DataCloneError: '.length), 'DataCloneError')
  }
  return error
}

export function transferList(options: unknown): unknown[] {
  if (options === undefined || options === null) return []
  const list = typeof options === 'object' && Symbol.iterator in options ? options : (options as { transfer?: unknown }).transfer
  if (list === undefined) return []
  if (list === null || typeof list !== 'object' || !(Symbol.iterator in list)) throw new TypeError("Failed to execute 'postMessage': The transfer list is not a sequence.")
  const items = Array.from(list as Iterable<unknown>)
  if (items.some((item) => item === null || (typeof item !== 'object' && typeof item !== 'function'))) {
    throw new TypeError("Failed to execute 'postMessage': Failed to convert a transfer list value to 'object'.")
  }
  return items
}

interface Transferable {
  check(item: object): void
  detach(item: object): void
  abandon?(item: object): void
}

const transferables = new Map<object, Transferable>()
let moving: ReadonlySet<object> = new Set()

export function transferable<T extends object>(cls: { prototype: T }, ways: { check(item: T): void; detach(item: T): void; abandon?(item: T): void }): void {
  transferables.set(cls.prototype, ways as Transferable)
}

export function inTransfer(item: object): boolean {
  return moving.has(item)
}

function waysOf(item: unknown): Transferable | undefined {
  return item !== null && typeof item === 'object' ? transferables.get(Object.getPrototypeOf(item)) : undefined
}

export function transferring(transfer: unknown[], send: (rest: unknown[]) => void, checkAfterSerializing = false): void {
  const own = transfer.filter(waysOf) as object[]
  own.forEach((item, i) => {
    if (own.indexOf(item) !== i) throw new DOMException(`Value at index ${transfer.lastIndexOf(item)} is a duplicate of an earlier value.`, 'DataCloneError')
    if (!checkAfterSerializing) waysOf(item)!.check(item)
  })
  const outer = moving
  moving = new Set(own)
  try {
    send(transfer.filter((item) => !waysOf(item)))
    if (checkAfterSerializing) for (const item of own) waysOf(item)!.check(item)
  } catch (error) {
    for (const item of own) waysOf(item)!.abandon?.(item)
    throw error
  } finally {
    moving = outer
  }
  for (const item of own) waysOf(item)!.detach(item)
}

export function structuredClone<T>(value: T, options?: { transfer?: unknown }): T {
  if (arguments.length < 1) throw new TypeError("Failed to execute 'structuredClone' on 'Window': 1 argument required, but only 0 present.")
  const list = options?.transfer === undefined ? [] : Array.from(options.transfer as Iterable<unknown>)
  const buffers: ArrayBuffer[] = []
  for (const item of list) {
    if (waysOf(item)) continue
    if (!(item instanceof ArrayBuffer)) throw new DOMException('Value at index ' + list.indexOf(item) + ' does not have a transferable type.', 'DataCloneError')
    if (buffers.includes(item)) throw new DOMException('ArrayBuffer at index ' + list.indexOf(item) + ' is a duplicate of an earlier ArrayBuffer.', 'DataCloneError')
    buffers.push(item)
  }
  let result: T | undefined
  try {
    transferring(list, () => {
      const bytes = host.serialize(value)
      if (buffers.some((buffer) => (buffer as { detached?: boolean }).detached)) {
        throw new DOMException('An ArrayBuffer is detached and could not be cloned.', 'DataCloneError')
      }
      result = host.deserialize(bytes) as T
    }, true)
  } catch (error) {
    throw cloneFailure(error)
  }
  for (const buffer of buffers) (buffer as ArrayBuffer & { transfer(): ArrayBuffer }).transfer()
  return result as T
}

export interface Posted {
  readonly data: unknown
  readonly ports: readonly MessagePort[]
}

export function posting(message: unknown, transfer: unknown[]): Posted {
  const ports = transfer.filter((item): item is MessagePort => item instanceof MessagePort)
  const [data, moved] = structuredClone([message, ports], { transfer })
  return { data, ports: moved }
}

const UNREADABLE = Symbol('unreadable')

let entangle: (a: MessagePort, b: MessagePort) => void
let sinkInto: (port: MessagePort, sink: (data: unknown) => void) => void
let receive: (port: MessagePort, data: unknown, ports?: readonly MessagePort[]) => void
let disentangled: (port: MessagePort) => void
let handOver: (from: MessagePort, to: MessagePort) => void
let neutered: (port: MessagePort) => boolean

const leaving = new Map<number, MessagePort>()
const arrived = new Map<MessagePort, MessagePort>()
let tokens = 1

export class MessagePort extends EventTarget {
  #other: MessagePort | null = null
  #started = false
  #closed = false
  #neutered = false
  #queue: { data: unknown; ports: readonly MessagePort[] }[] = []
  #sink: ((data: unknown) => void) | null = null

  constructor(...key: unknown[]) {
    illegal(key[0])
    super()
  }

  static {
    entangle = (a, b) => {
      a.#other = b
      b.#other = a
    }
    sinkInto = (port, sink) => {
      port.#sink = sink
    }
    receive = (port, data, ports = []) => {
      if (port.#closed) return
      if (!port.#started) return void port.#queue.push({ data, ports })
      host.setTimer(0, () => {
        if (port.#closed) return
        try {
          fire(port, data === UNREADABLE ? new MessageEvent('messageerror') : new MessageEvent('message', { data, ports: [...ports] }))
        } catch (error) {
          report(error)
        }
      })
    }
    disentangled = (port) => {
      host.setTimer(0, () => {
        try {
          fire(port, new Event('close'))
        } catch (error) {
          report(error)
        }
      })
    }
    handOver = (from, to) => {
      const other = from.#other
      to.#other = other
      if (other) other.#other = to
      to.#closed = from.#closed
      to.#queue = from.#queue
      to.#sink = from.#sink
      from.#other = null
      from.#queue = []
      from.#sink = null
      from.#neutered = true
    }
    neutered = (port) => port.#neutered
  }

  postMessage(message: unknown, transfer?: unknown): void {
    if (arguments.length < 1) throw new TypeError("Failed to execute 'postMessage' on 'MessagePort': 1 argument required, but only 0 present.")
    const list = transferList(transfer)
    if (list.includes(this)) throw new DOMException("Failed to execute 'postMessage' on 'MessagePort': Port at index " + list.indexOf(this) + ' contains the source port.', 'DataCloneError')
    const { data, ports } = posting(message, list)
    const other = this.#other
    if (!other || this.#closed || this.#neutered || ports.includes(other)) return
    if (other.#sink) {
      if (ports.length > 0) throw new DOMException('this port carries JSON only (MessagePort values are not JSON)', 'DataCloneError')
      other.#sink(data)
    } else receive(other, data, ports)
  }

  start(): void {
    if (this.#started || this.#neutered) return
    this.#started = true
    const queued = this.#queue
    this.#queue = []
    for (const { data, ports } of queued) receive(this, data, ports)
  }

  close(): void {
    if (this.#neutered) return
    this.#closed = true
    const other = this.#other
    this.#other = null
    if (!other) return
    other.#other = null
    disentangled(other)
  }

  get onmessage(): unknown {
    return this.#onmessage
  }
  set onmessage(value: unknown) {
    if (this.#onmessage) this.removeEventListener('message', this.#onmessage)
    this.#onmessage = typeof value === 'function' ? (value as (e: unknown) => void) : null
    if (this.#onmessage) {
      this.addEventListener('message', this.#onmessage)
      this.start()
    }
  }
  #onmessage: ((event: unknown) => void) | null = null
}
defineHandlers(MessagePort.prototype, ['messageerror', 'close'])
tag(MessagePort)

serializable(
  MessagePort,
  'MessagePort',
  (port) => {
    if (!inTransfer(port)) throw new DOMException('A MessagePort could not be cloned because it was not transferred.', 'DataCloneError')
    const token = tokens++
    leaving.set(token, port)
    return [token]
  },
  ([token]) => {
    const port = leaving.get(token as number)
    leaving.delete(token as number)
    const fresh = new MessagePort(KEY)
    if (port) arrived.set(port, fresh)
    return fresh
  },
  { storable: false },
)

transferable(MessagePort, {
  check: (port) => {
    if (neutered(port)) throw new DOMException('Port is already neutered.', 'DataCloneError')
  },
  abandon: (port) => {
    arrived.delete(port)
    for (const [token, leavingPort] of leaving) if (leavingPort === port) leaving.delete(token)
  },
  detach: (port) => {
    const fresh = arrived.get(port) ?? new MessagePort(KEY)
    arrived.delete(port)
    handOver(port, fresh)
  },
})

export class MessageChannel {
  readonly port1 = new MessagePort(KEY)
  readonly port2 = new MessagePort(KEY)

  constructor() {
    entangle(this.port1, this.port2)
  }
}
tag(MessageChannel)

export const PORT_LIMIT = 262144

export interface PortLine {
  send(line: string): void
  closed(): void
}

export interface LinePort {
  readonly port: MessagePort
  receive(line: string | null): void
  close(): void
}

export function linePort(line: PortLine): LinePort {
  const port = new MessagePort(KEY)
  const inner = new MessagePort(KEY)
  entangle(port, inner)
  let open = true
  sinkInto(inner, (data) => line.send(jsonLine(data)))
  inner.addEventListener('close', () => {
    open = false
    line.closed()
  })
  return {
    port,
    receive: (text) => {
      if (!open) return
      const data = text === null || utf8Length(text) > PORT_LIMIT ? UNREADABLE : parsed(text)
      if (data === UNREADABLE) receive(port, UNREADABLE)
      else inner.postMessage(data)
    },
    close: () => {
      open = false
      inner.close()
    },
  }
}

function parsed(text: string): unknown {
  try {
    return JSON.parse(text)
  } catch {
    return UNREADABLE
  }
}

function jsonLine(data: unknown): string {
  const why = notJson(data, new Set())
  if (why) throw new DOMException(`this port carries JSON only (${why})`, 'DataCloneError')
  const text = JSON.stringify(data)
  const size = utf8Length(text)
  if (size > PORT_LIMIT) throw new DOMException(`message is ${size} bytes, over the ${PORT_LIMIT}-byte limit of this port`, 'DataCloneError')
  return text
}

function notJson(value: unknown, seen: Set<object>): string | null {
  if (value === null || typeof value === 'string' || typeof value === 'boolean') return null
  if (typeof value === 'number') return Number.isFinite(value) ? null : `${value} is not a JSON number`
  if (typeof value !== 'object') return `${typeof value} values are not JSON`
  if (seen.has(value)) return 'it refers to itself'
  const proto = Object.getPrototypeOf(value)
  const plain = proto === null || (Object.getPrototypeOf(proto) === null && proto.constructor?.name === 'Object')
  if (!Array.isArray(value) && !plain) return `${proto?.constructor?.name ?? 'this object'} values are not JSON`
  seen.add(value)
  for (const item of Object.values(value)) {
    const why = notJson(item, seen)
    if (why) return why
  }
  seen.delete(value)
  return null
}

function utf8Length(text: string): number {
  let size = 0
  for (let i = 0; i < text.length; i++) {
    const code = text.charCodeAt(i)
    if (code < 0x80) size += 1
    else if (code < 0x800) size += 2
    else if (code >= 0xd800 && code < 0xdc00 && i + 1 < text.length) {
      size += 4
      i++
    } else size += 3
  }
  return size
}

export class BroadcastChannel extends EventTarget {
  #closed = false

  constructor(readonly name: string) {
    super()
  }

  postMessage(message: unknown): void {
    if (this.#closed) throw new DOMException('Channel is closed', 'InvalidStateError')
    structuredClone(message)
  }

  close(): void {
    this.#closed = true
  }
}
defineHandlers(BroadcastChannel.prototype, ['message', 'messageerror'])
tag(BroadcastChannel)
