import assert from 'node:assert/strict'
import { describe, test } from 'node:test'
import vm from 'node:vm'
import { Membrane, type MainOp, type WorldMode } from '../src/world/membrane'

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
  const membrane = new Membrane({ helper, bridge: (fn) => maker(fn) }, mode)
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
})
