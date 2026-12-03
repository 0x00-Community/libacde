import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { fileURLToPath } from 'node:url'
import { test } from 'node:test'
import vm from 'node:vm'
import { createWeb, page } from './harness.ts'

const SHAPE = `globalThis.__shape = (object, key) => {
  while (object && !Object.hasOwn(object, key)) object = Object.getPrototypeOf(object)
  if (!object) return null
  const d = Object.getOwnPropertyDescriptor(object, key)
  return (d.enumerable ? 'E' : '-') + (d.configurable ? 'C' : '-') + ('value' in d ? (d.writable ? 'W' : '-') + (typeof d.value === 'function' ? 'f' : 'v') : 'a')
}`

const plain = <T>(value: T): T => JSON.parse(JSON.stringify(value)) as T

function anyNative(): unknown {
  return new Proxy(function () {}, {
    get: (_target, key) => (key === 'then' ? undefined : key === Symbol.toPrimitive ? () => 0 : anyNative()),
    apply: () => anyNative(),
  })
}

test('Web IDL members have the descriptors Chrome gives them', async () => {
  using web = await page()
  web.run(SHAPE)
  const expected: [string, string, string][] = [
    ['MutationObserver.prototype', 'observe', 'ECWf'],
    ['MutationObserver.prototype', 'disconnect', 'ECWf'],
    ['MutationObserver.prototype', 'takeRecords', 'ECWf'],
    ['MutationObserver.prototype', 'constructor', '-CWf'],
    ['FileReader.prototype', 'readAsText', 'ECWf'],
    ['FileReader.prototype', 'readAsDataURL', 'ECWf'],
    ['FileReader.prototype', 'readAsArrayBuffer', 'ECWf'],
    ['FileReader.prototype', 'readAsBinaryString', 'ECWf'],
    ['FileReader.prototype', 'abort', 'ECWf'],
    ['FileReader.prototype', 'onload', 'ECa'],
    ['FileReader.prototype', 'DONE', 'E--v'],
    ['IntersectionObserver.prototype', 'observe', 'ECWf'],
    ['ResizeObserver.prototype', 'observe', 'ECWf'],
    ['EventTarget.prototype', 'addEventListener', 'ECWf'],
    ['Event.prototype', 'type', 'ECa'],
    ['Node.prototype', 'appendChild', 'ECWf'],
    ['Node.prototype', 'ELEMENT_NODE', 'E--v'],
    ['Node', 'ELEMENT_NODE', 'E--v'],
    ['Element.prototype', 'id', 'ECa'],
    ['TreeWalker.prototype', 'nextNode', 'ECWf'],
    ['XMLHttpRequest.prototype', 'open', 'ECWf'],
    ['XMLHttpRequest.prototype', 'send', 'ECWf'],
    ['XMLHttpRequest.prototype', 'onreadystatechange', 'ECa'],
    ['XMLHttpRequest.prototype', 'DONE', 'E--v'],
    ['WebSocket.prototype', 'send', 'ECWf'],
    ['WebSocket.prototype', 'OPEN', 'E--v'],
    ['DOMException.prototype', 'name', 'ECa'],
    ['DOMException.prototype', 'code', 'ECa'],
    ['Error.prototype', 'name', '-CWv'],
    ['Error.prototype', 'message', '-CWv'],
    ['Error.prototype', 'toString', '-CWf'],
    ['Response', 'json', 'ECWf'],
    ['URL', 'createObjectURL', 'ECWf'],
    ['AbortSignal', 'timeout', 'ECWf'],
    ['location', 'valueOf', '---f'],
    ['globalThis', 'fetch', 'ECWf'],
    ['globalThis', 'setTimeout', 'ECWf'],
    ['globalThis', 'atob', 'ECWf'],
    ['globalThis', 'getComputedStyle', 'ECWf'],
    ['globalThis', 'alert', 'ECWf'],
    ['globalThis', 'MutationObserver', '-CWf'],
    ['globalThis', 'Notification', '-CWf'],
    ['globalThis', 'console', '-CWv'],
    ['globalThis', 'IDBFactory', '-CWf'],
  ]
  const actual = expected.map(([where, key]) => [where, key, web.run<string | null>(`__shape(${where}, ${JSON.stringify(key)})`)] as const)
  assert.deepEqual(actual, expected)
  assert.equal(web.run('__shape(MutationObserver.prototype, Symbol.toStringTag)'), '-C-v')
  assert.equal(web.run('location.valueOf === Object.prototype.valueOf'), true)
  const visited = web.json<string[]>('(() => { const keys = []; for (const key in new FileReader()) keys.push(key); return keys })()')
  for (const key of ['readAsArrayBuffer', 'readAsBinaryString', 'readAsText', 'readAsDataURL', 'abort', 'onload', 'addEventListener']) assert.ok(visited.includes(key), `for...in visits ${key}`)
  assert.ok(!visited.includes('constructor'))
})

test('every member of every exposed interface is enumerable, internal helpers are not string keys, and engine builtins are untouched', () => {
  const builtins = vm.runInContext('Object.getOwnPropertyNames(globalThis)', vm.createContext({})) as string[]
  const fresh = vm.createContext({})
  using web = createWeb({ gpu: anyNative(), webgl: anyNative(), audio: anyNative(), codecs: anyNative(), capture: anyNative(), workers: anyNative(), device: anyNative() } as never)
  const report = `((builtins) => {
    const stop = new Set()
    for (const name of builtins) {
      const value = globalThis[name]
      if (typeof value === 'function') stop.add(value), value.prototype && stop.add(value.prototype)
    }
    stop.add(Object.getPrototypeOf(Uint8Array)).add(Object.getPrototypeOf(Uint8Array).prototype)
    const own = new Set(['constructor', 'length', 'name', 'prototype', 'arguments', 'caller'])
    const hidden = [], helpers = []
    let interfaces = 0
    for (const name of Object.getOwnPropertyNames(globalThis)) {
      if (builtins.includes(name)) continue
      const value = Object.getOwnPropertyDescriptor(globalThis, name).value
      if (typeof value !== 'function' || !/^[A-Z]/.test(name)) continue
      interfaces++
      for (const start of [value, value.prototype]) {
        for (let o = start; o && !stop.has(o); o = Object.getPrototypeOf(o)) {
          const label = o === start ? (start === value ? name : name + '.prototype') : name + '>' + (Object.hasOwn(o, 'constructor') ? o.constructor.name : '?')
          for (const key of Object.getOwnPropertyNames(o)) {
            if (own.has(key)) continue
            const d = Object.getOwnPropertyDescriptor(o, key)
            if (d.configurable && !d.enumerable) hidden.push(label + '.' + key)
            if (key.startsWith('_')) helpers.push(label + '.' + key)
          }
        }
      }
    }
    return { interfaces, hidden: [...new Set(hidden)], helpers: [...new Set(helpers)] }
  })`
  const result = plain(web.run<(names: string[]) => { interfaces: number; hidden: string[]; helpers: string[] }>(report)(builtins))
  assert.ok(result.interfaces > 400, `${result.interfaces} interfaces checked`)
  assert.deepEqual(result.hidden, [])
  assert.deepEqual(result.helpers, [])
  const leaked = web.json<string[]>(`[
    ['Request.prototype', 'bodyForClone'], ['TreeWalker.prototype', 'accept'], ['CanvasRenderingContext2D.prototype', 'resized'],
    ['WebGLRenderingContext.prototype', '_uniform'], ['VideoDecoder.prototype', 'output'], ['VideoDecoder.prototype', 'flushed'], ['VideoDecoder.prototype', 'open'],
    ['VideoDecoder.prototype', 'enqueue'], ['AudioEncoder.prototype', 'output'], ['WindowControlsOverlay', 'set'], ['WindowControlsOverlay', 'create'],
    ['BatteryManager', 'update'], ['IdleDetector', 'install'],
  ].filter(([where, key]) => key in where.split('.').reduce((o, k) => o[k], globalThis)).map(([where, key]) => where + '.' + key)`)
  assert.deepEqual(leaked, [])

  const shapes = `((builtins) => {
    const out = {}
    const shape = (o, k) => { const d = Object.getOwnPropertyDescriptor(o, k); return (d.enumerable ? 'E' : '-') + (d.configurable ? 'C' : '-') + ('value' in d ? (d.writable ? 'W' : '-') : 'a') }
    for (const name of builtins) {
      const value = globalThis[name]
      if (typeof value !== 'function' && (typeof value !== 'object' || value === null)) continue
      for (const [label, o] of [[name, value], [name + '.prototype', value.prototype]]) {
        if (!o || (typeof o !== 'object' && typeof o !== 'function')) continue
        for (const key of Reflect.ownKeys(o)) out[label + '.' + String(key)] = shape(o, key)
      }
    }
    return out
  })`
  const before = (vm.runInContext(shapes, fresh) as (names: string[]) => Record<string, string>)(builtins)
  const after = web.run<(names: string[]) => Record<string, string>>(shapes)(builtins)
  const changed = Object.keys(before).filter((key) => key in after && after[key] !== before[key]).map((key) => `${key} ${before[key]} -> ${after[key]}`)
  assert.deepEqual(changed, [])
})

test('zone.js 0.15: the patched MutationObserver observes and the patched FileReader reads, in the zone that started them', async () => {
  using web = await page('<!doctype html><html><body><div id="host"></div></body></html>')
  const zone = readFileSync(fileURLToPath(import.meta.resolve('zone.js')), 'utf8')
  vm.runInContext(zone, web.context, { filename: 'zone.js' })
  assert.equal(web.run('typeof Zone === "function" && typeof window.__zone_symbol__MutationObserver === "function" && MutationObserver !== window.__zone_symbol__MutationObserver'), true, 'zone.js replaced MutationObserver')
  assert.equal(web.run('typeof window.__zone_symbol__FileReader === "function" && FileReader !== window.__zone_symbol__FileReader'), true, 'zone.js replaced FileReader')
  web.run(`
    globalThis.seen = []
    Zone.current.fork({ name: 'app' }).run(() => {
      const observer = new MutationObserver((records) => seen.push(['mutation', records.length, records[0].addedNodes[0].id, Zone.current.name]))
      observer.observe(document.getElementById('host'), { childList: true })
      const reader = new FileReader()
      reader.onload = () => seen.push(['load', reader.result, Zone.current.name])
      reader.readAsText(new Blob(['zoned text']))
      const p = document.createElement('p')
      p.id = 'added'
      document.getElementById('host').appendChild(p)
      seen.push(['methods', typeof observer.observe, typeof observer.disconnect, typeof observer.takeRecords, typeof reader.readAsText, typeof reader.abort])
    })
  `)
  for (let i = 0; i < 10 && web.json<unknown[]>('seen').length < 3; i++) await web.wait(5)
  assert.deepEqual(web.json('seen'), [
    ['methods', 'function', 'function', 'function', 'function', 'function'],
    ['mutation', 1, 'added', 'app'],
    ['load', 'zoned text', 'app'],
  ])
})
