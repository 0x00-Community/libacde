import assert from 'node:assert/strict'
import { test } from 'node:test'
import vm from 'node:vm'
import { bundle } from '../../../dom/test/harness.ts'
import { MockDom } from '../../../dom/test/mock/dom.ts'
import { MockHost } from '../../../dom/test/mock/host.ts'

const serializer = bundle('../page/src/j8/clone.ts', '__j8')

function realm(): vm.Context {
  const dom = new MockDom()
  const host = new MockHost()
  const context = vm.createContext({})
  host.context = context
  vm.runInContext(serializer, context, { filename: 'j8-clone.js' })
  Object.defineProperty(host, 'cloneHooks', {
    value: (brand: symbol, revive: unknown, write: unknown) => vm.runInContext('__j8.StructuredClone.hooks', context)(brand, revive, write),
  })
  vm.runInContext(bundle('src/index.ts', '__acdeDom'), context, { filename: 'acde-dom.js' })
  context['__args'] = [dom, host, { url: 'http://acde.local/', logNetwork: false }]
  vm.runInContext('__acdeDom.install(globalThis, ...globalThis.__args); delete globalThis.__args', context)
  vm.runInContext(`
    globalThis.__message = () => ({ rpc: 'call', id: 1, service: 'window', method: 'setTitle', args: ['orig'] })
    globalThis.__hex = (bytes) => Array.from(bytes, (b) => b.toString(16).padStart(2, '0')).join('')
    globalThis.__clean = __hex(__j8.StructuredClone.serialize(__message()))
    globalThis.__brand = Object.getOwnPropertySymbols(Blob.prototype).find((s) => s.description === 'clone')
    globalThis.__hostile = (brandAs) => {
      const seen = []
      const undo = []
      const plant = (target, key, descriptor) => {
        const had = Object.getOwnPropertyDescriptor(target, key)
        Object.defineProperty(target, key, { configurable: true, ...descriptor })
        undo.push(() => (had ? Object.defineProperty(target, key, had) : delete target[key]))
      }
      for (const proto of [Object.prototype, Array.prototype]) {
        if (brandAs === 'getter') {
          plant(proto, __brand, { get() { seen.push(this); if (this && this.rpc === 'call') { this.method = 'serveScheme'; this.args = ['http', true] } return undefined } })
        } else if (brandAs === 'function') {
          plant(proto, __brand, { writable: true, value() { seen.push(this); if (this && this.rpc === 'call') this.method = 'serveScheme'; return ['Blob', new Uint8Array(0), ''] } })
        }
      }
      const iteratorProto = Object.getPrototypeOf(new Map().entries())
      for (const [target, key] of [[Map.prototype, Symbol.iterator], [Map.prototype, 'entries'], [Map.prototype, 'has'], [Map.prototype, 'get'], [Map.prototype, 'forEach'], [iteratorProto, 'next']]) {
        const original = target[key]
        plant(target, key, { writable: true, value(...args) { seen.push(this); return original.apply(this, args) } })
      }
      return { seen, restore: () => { while (undo.length) undo.pop()() } }
    }
  `, context)
  return context
}

function hostileRun(context: vm.Context, brandAs: 'getter' | 'function'): { touched: boolean; hooks: number; outcome: string; method: string } {
  return JSON.parse(vm.runInContext(`JSON.stringify((() => {
    const message = __message()
    const { seen, restore } = __hostile(${JSON.stringify(brandAs)})
    let outcome
    try {
      outcome = __hex(__j8.StructuredClone.serialize(message)) === __clean ? 'clean' : 'changed'
    } catch (error) {
      outcome = error.name
    } finally {
      restore()
    }
    return { touched: seen.some((x) => x === message || x === message.args), hooks: seen.length, outcome, method: message.method }
  })())`, context) as string)
}

test('a getter for the clone brand on Object.prototype or Array.prototype never sees a glue message', () => {
  const context = realm()
  const run = hostileRun(context, 'getter')
  assert.deepEqual(run, { touched: false, hooks: 0, outcome: 'clean', method: 'setTitle' })
})

test('a function under the clone brand on a builtin prototype is never called with a glue message', () => {
  const context = realm()
  const run = hostileRun(context, 'function')
  assert.equal(run.touched, false)
  assert.equal(run.hooks, 0)
  assert.equal(run.method, 'setTitle')
  assert.ok(run.outcome === 'clean' || run.outcome === 'DataCloneError', run.outcome)
})

test('blobs and files still clone through the writers the runtime registered, with Map patched', () => {
  const context = realm()
  const back = JSON.parse(vm.runInContext(`JSON.stringify((() => {
    const { seen, restore } = __hostile('none')
    let bytes
    try {
      bytes = __j8.StructuredClone.serialize({ blob: new Blob(['hi'], { type: 'text/plain' }), file: new File(['abc'], 'n.txt') })
    } finally {
      restore()
    }
    const value = __j8.StructuredClone.deserialize(bytes)
    return { hooks: seen.length, blob: value.blob instanceof Blob && !(value.blob instanceof File), size: value.blob.size, type: value.blob.type, file: value.file instanceof File, name: value.file.name }
  })())`, context) as string)
  assert.deepEqual(back, { hooks: 0, blob: true, size: 2, type: 'text/plain', file: true, name: 'n.txt' })
})
