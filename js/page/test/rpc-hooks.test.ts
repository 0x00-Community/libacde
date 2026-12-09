import assert from 'node:assert/strict'
import { test } from 'node:test'
import { fileURLToPath } from 'node:url'
import vm from 'node:vm'
import { buildSync } from 'esbuild'

const page = fileURLToPath(new URL('..', import.meta.url))

const glue = buildSync({
  stdin: { contents: "export { Rpc } from './src/rpc.ts'\nexport { bindNatives } from './src/sys/natives.ts'\n", resolveDir: page, loader: 'ts' },
  bundle: true, write: false, format: 'iife', globalName: '__rpc', platform: 'browser', target: 'es2023', logLevel: 'error',
}).outputFiles[0]!.text

function realm(): vm.Context {
  const context = vm.createContext({})
  vm.runInContext(glue, context, { filename: 'rpc.js' })
  vm.runInContext(`
    globalThis.__logged = []
    __rpc.bindNatives({ host: { logEnabled: () => false, log(level, target, text) { __logged[__logged.length] = text }, clock: () => 0 } })
    class Named extends Error { get name() { return 'NotAllowedError' } }
    globalThis.__arm = () => {
      const RA = Reflect.apply, RC = Reflect.construct, GD = Reflect.getOwnPropertyDescriptor, DP = Reflect.defineProperty, OK = Reflect.ownKeys
      const hits = []
      let armed = false
      let inside = false
      const note = (label) => { if (armed && !inside) { inside = true; hits[hits.length] = label + ' @ ' + new Error().stack.split('\\n').slice(2, 6).join(' / '); inside = false } }
      const undo = []
      const plant = (target, key, descriptor) => {
        const found = GD(target, key)
        if (found && !found.configurable && !found.writable) return
        const had = found && { __proto__: null, ...found }
        if (DP(target, key, { __proto__: null, configurable: true, ...descriptor })) undo[undo.length] = () => (had ? DP(target, key, had) : delete target[key])
      }
      const wrap = (target, label) => {
        for (const key of OK(target)) {
          if (key === 'constructor') continue
          const had = GD(target, key)
          if (!had || typeof had.value !== 'function') continue
          const original = had.value
          const name = label + '.' + String(key)
          plant(target, key, { writable: true, enumerable: had.enumerable, value: function (...args) {
            note(name)
            return new.target ? RC(original, args, new.target) : RA(original, this, args)
          } })
        }
      }
      const iterators = [Object.getPrototypeOf([][Symbol.iterator]()), Object.getPrototypeOf(new Map().entries()), Object.getPrototypeOf(Object.getPrototypeOf([][Symbol.iterator]()))]
      const targets = [
        [Array, 'Array'], [Array.prototype, 'Array.p'], [Object, 'Object'], [Object.prototype, 'Object.p'], [Map.prototype, 'Map.p'],
        [Set.prototype, 'Set.p'], [WeakMap.prototype, 'WeakMap.p'], [FinalizationRegistry.prototype, 'FR.p'], [Promise, 'Promise'],
        [Promise.prototype, 'Promise.p'], [Function.prototype, 'Function.p'], [Reflect, 'Reflect'], [JSON, 'JSON'], [String.prototype, 'String.p'],
        [Error, 'Error'], [Error.prototype, 'Error.p'], [iterators[0], 'ArrayIter.p'], [iterators[1], 'MapIter.p'], [iterators[2], 'Iter.p'],
      ]
      for (const [target, label] of targets) wrap(target, label)
      const keys = ['rpc', 'id', 'fn', 'args', 'value', 'error', 'refs', 'service', 'method', 'text', 'name', 'message', 'fields', 'resolve', 'reject',
        'timed', 'then', 'get', 'set', 'writable', 'enumerable', 'configurable', '__acdeFn', '0', '1', '2', Symbol.iterator, Symbol.hasInstance]
      for (const key of keys) {
        if (GD(Object.prototype, key)) continue
        plant(Object.prototype, key, { get() { note('get ' + String(key)); return undefined }, set(v) { DP(this, key, { __proto__: null, value: v, writable: true, enumerable: true, configurable: true }) } })
      }
      for (const key of ['0', '1', '2']) {
        plant(Array.prototype, key, { get() { note('get Array.p[' + key + ']'); return undefined }, set(v) { DP(this, key, { __proto__: null, value: v, writable: true, enumerable: true, configurable: true }) } })
      }
      plant(Error, Symbol.hasInstance, { value: function (value) { note('Error[@@hasInstance]'); return RA(Function.prototype[Symbol.hasInstance], this, [value]) } })
      const Original = Promise
      plant(globalThis, 'Promise', { writable: true, value: new Proxy(Original, { construct(target, args, newTarget) { note('new Promise'); return RC(target, args, newTarget === globalThis.Promise ? target : newTarget) } }) })
      armed = true
      return { hits, stop: () => { armed = false; while (undo.length) undo.pop()() } }
    }
    globalThis.__run = async (done) => {
      const toA = [], toB = []
      const a = new __rpc.Rpc((message) => { toB[toB.length] = message })
      const b = new __rpc.Rpc((message) => { toA[toA.length] = message })
      let atA = 0, atB = 0
      const settle = async () => {
        for (let round = 0; round < 16; round++) {
          while (atB < toB.length) b.receive(toB[atB++])
          while (atA < toA.length) a.receive(toA[atA++])
          await null
        }
      }
      b.serve(async (service, method, args) => {
        if (method === 'echo') return args
        if (method === 'call back') {
          args[0]('back', { deep: ['x'] })
          return 'called'
        }
        if (method === 'named') throw new Named('not now')
        throw new TypeError('refused')
      })
      const { hits, stop } = __arm()
      const out = {}
      try {
        const echoed = a.call('svc', 'echo', ['x', { y: [1, 2] }])
        await settle()
        const back = await echoed
        out.echo = back[0] + ':' + back[1].y[1]
        let got = null
        const called = a.call('svc', 'call back', [(text, more) => { got = text + ':' + more.deep[0] }])
        await settle()
        out.called = (await called) + ' ' + got
        const failed = a.call('svc', 'fail', [])
        await settle()
        try { await failed; out.failed = 'resolved' } catch (error) { out.failed = error.name + ': ' + error.message }
        const named = a.call('svc', 'named', [])
        await settle()
        try { await named; out.named = 'resolved' } catch (error) { out.named = error.name + ': ' + error.message }
        const throwing = a.call('svc', 'call back', [() => { throw 'a thrown string' }])
        await settle()
        out.thrown = await throwing
      } finally {
        stop()
      }
      out.thrown = out.thrown + ' / ' + __logged.join(' | ')
      out.hits = hits
      done(out)
    }
  `, context)
  return context
}

interface Run {
  readonly echo: string
  readonly called: string
  readonly failed: string
  readonly named: string
  readonly thrown: string
  readonly hits: readonly string[]
}

const RESOLVING_A_PROMISE_WITH_AN_OBJECT_READS_ITS_THEN = 'get then'

test("the glue's RPC calls, answers and callbacks run no builtin the page can patch", async () => {
  const context = realm()
  const run = await new Promise<Run>((done) => {
    context['__done'] = done
    vm.runInContext('void __run(__done)', context)
  })
  assert.equal(run.echo, 'x:2')
  assert.equal(run.called, 'called back:x')
  assert.equal(run.failed, 'TypeError: refused')
  assert.equal(run.named, 'NotAllowedError: not now', 'an error whose name is a getter keeps it')
  assert.equal(run.thrown, 'called / callback failed: a thrown string', 'a callback may throw what it likes')
  const hooked = [...run.hits].filter((hit) => !hit.startsWith(RESOLVING_A_PROMISE_WITH_AN_OBJECT_READS_ITS_THEN))
  assert.deepEqual(hooked, [])
})
