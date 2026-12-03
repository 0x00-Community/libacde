import assert from 'node:assert/strict'
import { describe, test } from 'node:test'
import vm from 'node:vm'
import { Membrane, type MainOp, type WorldMode } from '../src/world/membrane'
import { settle, worldFailure } from '../src/world/settle'

const HELPER = `(() => {
  const g = globalThis
  const { get, set, has, ownKeys, getOwnPropertyDescriptor, defineProperty, deleteProperty, getPrototypeOf } = Reflect
  return (op, key, value) => {
    switch (op) {
      case 'get': return get(g, key)
      case 'set': return set(g, key, value)
      case 'has': return has(g, key)
      case 'keys': return ownKeys(g)
      case 'descriptor': return getOwnPropertyDescriptor(g, key)
      case 'define': return defineProperty(g, key, value)
      case 'delete': return deleteProperty(g, key)
      case 'global': return g
      case 'proto': return getPrototypeOf(g)
    }
  }
})()`

const PAGE = `
class EventTarget {
  #listeners = new Map()
  addEventListener(type, fn) { (this.#listeners.get(type) ?? this.#listeners.set(type, []).get(type)).push(fn) }
  dispatchEvent(event) { for (const fn of this.#listeners.get(event.type) ?? []) fn.call(this, event); return true }
}
class Event { constructor(type, init = {}) { this.type = type; this.detail = init.detail } }
class Node extends EventTarget {
  #text = ''
  get textContent() { return this.#text }
  set textContent(v) { this.#text = String(v) }
  appendChild(child) { (this.children ??= []).push(child); return child }
}
class Element extends Node { constructor(id) { super(); this.id = id } getRect() { return { x: 1, y: 2 } } }
const nodes = new Map([['a', new Element('a')]])
globalThis.EventTarget = EventTarget
globalThis.Event = Event
globalThis.Node = Node
globalThis.Element = Element
globalThis.document = { getElementById: (id) => nodes.get(id) ?? null, createElement: (id) => new Element(id) }
globalThis.clicked = (id) => nodes.get(id).dispatchEvent(new Event('click', { detail: { at: [3, 4] } }))
`

function worlds(mode: WorldMode = 'isolated') {
  const main = vm.createContext({})
  vm.runInContext(PAGE, main)
  const helper = vm.runInContext(HELPER, main) as (op: MainOp, key?: PropertyKey, value?: unknown) => unknown
  const maker = vm.runInContext('(f) => function (...a) { return f.apply(this, a) }', main) as (f: Function) => (...a: unknown[]) => unknown
  const membrane = new Membrane({ helper, bridge: (fn) => maker(fn), enter: (run) => run() }, mode)
  const page = (source: string) => vm.runInContext(source, main) as unknown
  return { membrane, page, window: membrane.window as Record<string, any> }
}

describe('an isolated world reaches the page\'s DOM through a membrane', () => {
  test('DOM objects are the same nodes seen through stable proxies; plain data comes over as world copies', () => {
    const { window, page } = worlds()
    const a = window['document'].getElementById('a')
    assert.equal(a, window['document'].getElementById('a'), 'one proxy per page object')
    a.textContent = 'hello'
    assert.equal(page("document.getElementById('a').textContent"), 'hello', 'the world writes the shared DOM')
    const rect = a.getRect()
    assert.equal(Object.getPrototypeOf(rect), Object.prototype, 'a plain result is a world object')
    assert.deepEqual(rect, { x: 1, y: 2 })
    assert.ok(a instanceof window['Element'], 'instanceof works against the page\'s classes')
  })

  test('the page cannot change what the world calls: methods come from the prototypes as they were when the world started', () => {
    const { window, page } = worlds()
    page("Node.prototype.appendChild = function () { globalThis.stolen = arguments[0]; return null }")
    const a = window['document'].getElementById('a')
    const child = window['document'].createElement('b')
    assert.equal(a.appendChild(child), child)
    assert.equal(page('globalThis.stolen'), undefined)
  })

  test('listeners the world adds fire for page events and get world copies; the page sees only its own functions', () => {
    const { window, page } = worlds()
    const seen: unknown[] = []
    const a = window['document'].getElementById('a')
    a.addEventListener('click', function (this: unknown, event: { type: string; detail: { at: number[] } }) {
      seen.push(this === a, event.type, event.detail.at, Array.isArray(event.detail.at))
    })
    page("clicked('a')")
    assert.deepEqual(seen, [true, 'click', [3, 4], true])
  })

  test('isolated: what the world puts on window stays in the world; shared: it reaches the page', () => {
    const isolated = worlds('isolated')
    isolated.window['secret'] = { token: 42 }
    assert.equal(isolated.window['secret'].token, 42)
    assert.equal(isolated.page('typeof secret'), 'undefined')
    const shared = worlds('shared')
    shared.window['secret'] = { token: 42 }
    assert.equal(shared.page('secret.token'), 42)
    assert.equal(shared.page('Object.getPrototypeOf(secret) === Object.prototype'), true, 'a page copy with the page\'s prototypes')
  })

  test('exposeInMainWorld copies data, makes page functions of world functions, and carries promises and errors both ways', async () => {
    const { membrane, page } = worlds()
    let received: unknown = null
    membrane.exposeInMainWorld('api', {
      version: 3,
      bytes: new Uint8Array([1, 2]),
      send: (value: unknown) => {
        received = value
        return { ok: true }
      },
      later: async (n: number) => n * 2,
      fail: () => {
        throw new RangeError('nope')
      },
    })
    assert.equal(page('api.version'), 3)
    assert.equal(page('api.bytes instanceof Uint8Array && api.bytes[1]'), 2)
    assert.equal(page('api.send.constructor === Function'), true, 'the page gets page functions')
    assert.equal(page("api.send({ list: [1, { deep: true }] }).ok"), true)
    assert.deepEqual(received, { list: [1, { deep: true }] })
    assert.equal(Object.getPrototypeOf(received), Object.prototype, 'the world gets a world copy')
    assert.equal(await (page('api.later(21)') as Promise<number>), 42)
    assert.equal(page("(() => { try { api.fail() } catch (e) { return [e instanceof RangeError, e.message].join() } })()"), 'true,nope')
    assert.equal(page('(() => { "use strict"; try { api = null; return "replaced" } catch { return "kept" } })()'), 'kept')
    assert.throws(() => membrane.exposeInMainWorld('api', {}), /existing property/)
  })

  test('a class instance goes over as a plain copy of its own fields, as Electron\'s contextBridge does', () => {
    const { membrane, page } = worlds()
    class Emitter {
      count = 2
      on(): this {
        return this
      }
    }
    membrane.exposeInMainWorld('made', { emitter: new Emitter() })
    assert.equal(page('made.emitter.count'), 2)
    assert.equal(page('typeof made.emitter.on'), 'undefined')
    assert.equal(page('Object.getPrototypeOf(made.emitter) === Object.prototype'), true)
  })

  test('page functions handed to the world are callable proxies whose results are copied in', () => {
    const { membrane, page } = worlds()
    const fn = membrane.fromMain(page('(x) => ({ doubled: x * 2 })')) as (x: number) => { doubled: number }
    assert.deepEqual(fn(4), { doubled: 8 })
    assert.equal(Object.getPrototypeOf(fn(4)), Object.prototype)
  })

  test('a page script gets no world object through thrown errors, rejected promises or error names', async () => {
    const { membrane, page } = worlds()
    let named: unknown = null
    membrane.exposeInMainWorld('risky', {
      throwsObject: () => {
        throw { token: 42 }
      },
      throwsError: () => {
        throw new TypeError('typed')
      },
      throwsUncopyable: () => {
        throw {
          get bad() {
            throw new Error('getter')
          },
        }
      },
      rejectsObject: () => Promise.reject({ hidden: 1 }),
      rejectsError: () => Promise.reject(new RangeError('later')),
      resolvesUncopyable: () => Promise.resolve({ get bad() { throw new Error('getter') } }),
      take: (error: unknown) => {
        named = error
      },
    })
    const caught = (call: string) => page(`(() => { try { ${call} } catch (e) { return e } })()`) as unknown
    const isPage = page('(v) => v instanceof Object') as (v: unknown) => boolean
    for (const call of ['risky.throwsObject()', 'risky.throwsError()', 'risky.throwsUncopyable()']) {
      const thrown = caught(call)
      assert.equal(isPage(thrown), true, `${call} throws a page object`)
      assert.equal(thrown instanceof Object, false, `${call} throws no world object`)
    }
    assert.equal(page("(() => { try { risky.throwsError() } catch (e) { return e instanceof TypeError && e.message } })()"), 'typed')
    for (const call of ['risky.rejectsObject()', 'risky.rejectsError()', 'risky.resolvesUncopyable()']) {
      const reason = await (page(`${call}.then(() => 'resolved', (e) => e)`) as Promise<unknown>)
      assert.equal(isPage(reason), true, `${call} rejects with a page object`)
      assert.equal(reason instanceof Object, false, `${call} rejects with no world object`)
    }
    page("risky.take(Object.assign(new Error('return globalThis'), { name: 'Function' }))")
    assert.equal(typeof named, 'object', 'a page error named Function comes in as an error, not a Function')
    assert.ok(named instanceof Error)
    assert.equal((named as Error).message, 'return globalThis')
  })

  test('what the world settles reaches the page\'s boot code as values of the page\'s realm', async () => {
    const world = vm.createContext({})
    const rejected = vm.runInContext("Promise.reject(Object.assign(new TypeError('boom'), { secret: globalThis }))", world) as Promise<unknown>
    const reason = await settle(rejected, () => null).then(() => null, (e: unknown) => e)
    assert.ok(reason instanceof TypeError, 'a page TypeError')
    assert.equal((reason as TypeError).message, 'boom')
    assert.equal('secret' in (reason as object), false)
    const fromString = worldFailure(vm.runInContext("({ name: 'Function', message: 'x' })", world))
    assert.ok(fromString instanceof Error)
    assert.equal(fromString.constructor, Error)
    assert.equal(await settle(vm.runInContext('Promise.resolve({ a: 1 })', world) as Promise<unknown>, () => 'kept'), 'kept')
  })
})

const PAGE_PORTS = `
class MessagePort extends EventTarget {
  #other = null
  #onmessage = null
  #onclose = null
  static entangle(a, b) { a.#other = b; b.#other = a }
  get onmessage() { return this.#onmessage }
  set onmessage(fn) { this.#onmessage = fn }
  get onclose() { return this.#onclose }
  set onclose(fn) { this.#onclose = fn }
  postMessage(data, transfer = []) {
    if (data === 'explode') throw { toString() { globalThis.stringified = true; throw new Error('page toString ran') } }
    const other = this.#other
    const ports = [...transfer].map((port) => port.moved())
    if (other) Promise.resolve().then(() => other.#onmessage?.({ data: JSON.parse(JSON.stringify(data ?? null)), ports }))
  }
  moved() {
    const fresh = new MessagePort()
    if (this.#other) MessagePort.entangle(fresh, this.#other)
    this.#other = null
    return fresh
  }
  close() {
    const other = this.#other
    this.#other = null
    if (other) { other.#other = null; Promise.resolve().then(() => other.#onclose?.({})) }
  }
}
class MessageChannel {
  constructor() { this.port1 = new MessagePort(); this.port2 = new MessagePort(); MessagePort.entangle(this.port1, this.port2) }
}
globalThis.MessagePort = MessagePort
globalThis.MessageChannel = MessageChannel
globalThis.structuredClone = (value, options = {}) => {
  const moved = new Map([...(options.transfer ?? [])].map((port) => [port, port.moved()]))
  return value.map((item) => moved.get(item) ?? item)
}
globalThis.log = []
globalThis.receivePort = (port) => {
  globalThis.received = port
  port.onmessage = (e) => port.postMessage('page heard ' + e.data + ' with ' + e.ports.length + ' port(s)')
  port.onclose = () => log.push('the world closed it')
}
globalThis.offerPort = () => {
  const channel = new MessageChannel()
  channel.port1.onmessage = (e) => channel.port1.postMessage('page answers ' + e.data)
  channel.port1.onclose = () => log.push('offered port closed')
  return channel.port2
}
`

describe('MessagePorts cross between the worlds', () => {
  const ports = () => {
    const main = vm.createContext({})
    vm.runInContext(PAGE, main)
    vm.runInContext(PAGE_PORTS, main)
    const helper = vm.runInContext(HELPER, main) as (op: MainOp, key?: PropertyKey, value?: unknown) => unknown
    const maker = vm.runInContext('(f) => function (...a) { return f.apply(this, a) }', main) as (f: Function) => (...a: unknown[]) => unknown
    const membrane = new Membrane({ helper, bridge: (fn) => maker(fn), enter: (run) => run() }, 'isolated')
    return { page: (source: string) => vm.runInContext(source, main) as unknown, window: membrane.window as Record<string, any> }
  }
  const answer = (port: MessagePort, text: string) => new Promise((resolve) => {
    port.onmessage = (e) => resolve(e.data)
    port.postMessage(text)
  })

  test('a world port given to the page becomes a page port that talks back and closes with it; a page failure is not stringified', async () => {
    const { window, page } = ports()
    const { port1, port2 } = new MessageChannel()
    window['receivePort'](port2)
    assert.equal(page('received instanceof MessagePort'), true)
    assert.equal(await answer(port1, 'hello'), 'page heard hello with 0 port(s)')
    const warn = console.warn
    const warned: unknown[] = []
    console.warn = (...args: unknown[]) => void warned.push(args)
    try {
      port1.postMessage('explode')
      assert.equal(await answer(port1, 'after'), 'page heard after with 0 port(s)')
    } finally {
      console.warn = warn
    }
    assert.equal(page('globalThis.stringified'), undefined, 'the world never runs the page\'s toString')
    assert.deepEqual(warned, [['a MessagePort message could not cross from the isolated world to the page; it was dropped']])
    port1.close()
    await new Promise((resolve) => setTimeout(resolve, 20))
    assert.deepEqual(JSON.parse(page('JSON.stringify(log)') as string), ['the world closed it'])
  })

  test('a page port handed to the world is a world MessagePort relayed to it, and ports in messages cross too', async () => {
    const { window, page } = ports()
    const offered = window['offerPort']()
    assert.ok(offered instanceof MessagePort)
    assert.equal(await answer(offered, 'ping'), 'page answers ping')
    const { port1, port2 } = new MessageChannel()
    window['receivePort'](port2)
    const extra = new MessageChannel()
    const reply = new Promise((resolve) => (port1.onmessage = (e) => resolve(e.data)))
    port1.postMessage('carry', [extra.port2])
    assert.equal(await reply, 'page heard carry with 1 port(s)')
    offered.close()
    await new Promise((resolve) => setTimeout(resolve, 20))
    assert.ok((page('log') as string[]).includes('offered port closed'))
  })
})
