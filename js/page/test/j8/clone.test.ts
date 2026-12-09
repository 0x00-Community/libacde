import assert from 'node:assert/strict'
import { describe, test } from 'node:test'
import { StructuredClone } from '../../src/j8/clone.ts'

const round = <T>(value: T): T => StructuredClone.deserialize(StructuredClone.serialize(value)) as T

function planted(touched: string[], undo: (() => void)[]): void {
  const keys = ['value', 'get', 'set', 'enumerable', 'writable']
  for (let i = 0; i < keys.length; i++) {
    const key = keys[i]!
    Reflect.defineProperty(Object.prototype, key, { __proto__: null, configurable: true, get: () => void (touched[touched.length] = `Object.prototype.${key}`) } as PropertyDescriptor)
    undo[undo.length] = () => Reflect.deleteProperty(Object.prototype, key)
  }
}

function patching(meddle: (args: unknown[]) => void) {
  const { apply, defineProperty, getOwnPropertyDescriptor, getPrototypeOf } = Reflect
  const touched: string[] = []
  const undo: (() => void)[] = []
  const inherited = (target: object, key: PropertyKey): PropertyDescriptor | undefined => {
    for (let at: object | null = target; at; at = getPrototypeOf(at)) {
      const found = getOwnPropertyDescriptor(at, key)
      if (found) return found
    }
    return undefined
  }
  const spy = (target: object, key: PropertyKey, name: string) => {
    const own = getOwnPropertyDescriptor(target, key)
    const was = inherited(target, key)?.value as (...a: unknown[]) => unknown
    const value = function (this: unknown, ...args: unknown[]) {
      touched[touched.length] = name
      meddle(args)
      return new.target ? new (was as unknown as new (...a: unknown[]) => unknown)(...args) : apply(was, this, args)
    }
    defineProperty(target, key, { configurable: true, writable: true, value })
    undo[undo.length] = () => (own ? defineProperty(target, key, own) : delete (target as Record<PropertyKey, unknown>)[key])
  }
  const restore = () => {
    for (let i = undo.length - 1; i >= 0; i--) undo[i]!()
  }
  return { touched, undo, spy, restore }
}

describe('StructuredClone', () => {
  test('primitives, wrappers and lone surrogates come back as they were', () => {
    for (const value of [undefined, null, true, false, 0, -0, NaN, Infinity, 1.5, 10n, '', 'héllo', '\ud800x']) assert.ok(Object.is(round(value), value))
    assert.equal(round(Object(false)).valueOf(), false)
    assert.equal(round(Object(3)).valueOf(), 3)
    assert.equal(round(Object(7n)).valueOf(), 7n)
    assert.equal(round(Object('s')).valueOf(), 's')
  })

  test('dates, regular expressions, maps and sets keep their kind', () => {
    const date = round(new Date(1700000000000))
    assert.ok(date instanceof Date)
    assert.equal(date.getTime(), 1700000000000)
    const re = round(/a+b/gi)
    assert.ok(re instanceof RegExp)
    assert.equal(re.source, 'a+b')
    assert.equal(re.flags, 'gi')
    const map = round(new Map<unknown, unknown>([[1, 'one'], ['k', new Set([1, 2])]]))
    assert.ok(map instanceof Map)
    assert.equal(map.get(1), 'one')
    assert.deepEqual([...(map.get('k') as Set<number>)], [1, 2])
  })

  test('shared and cyclic references stay shared', () => {
    const inner = { x: 1 }
    const outer: Record<string, unknown> = { a: inner, b: inner }
    outer.self = outer
    const back = round(outer)
    assert.equal(back.a, back.b)
    assert.equal(back.self, back)
  })

  test('typed arrays keep their kind, offset and the buffer they share', () => {
    const buffer = new ArrayBuffer(16)
    const bytes = new Uint8Array(buffer, 4, 8)
    bytes.set([1, 2, 3])
    const floats = new Float64Array(buffer, 8, 1)
    const back = round({ bytes, floats, view: new DataView(buffer, 2, 4) })
    assert.ok(back.bytes instanceof Uint8Array)
    assert.equal(back.bytes.byteOffset, 4)
    assert.equal(back.bytes.length, 8)
    assert.deepEqual([...back.bytes.slice(0, 3)], [1, 2, 3])
    assert.ok(back.floats instanceof Float64Array)
    assert.equal(back.bytes.buffer, back.floats.buffer)
    assert.ok(back.view instanceof DataView)
    assert.equal(back.view.byteLength, 4)
  })

  test('errors keep a known name and their own message', () => {
    const back = round(new RangeError('too far'))
    assert.ok(back instanceof RangeError)
    assert.equal(back.message, 'too far')
    class Custom extends Error {
      override name = 'Custom'
    }
    assert.equal(round(new Custom('x')).constructor, Error)
  })

  test('sparse arrays keep their holes and do not read inherited indices', () => {
    const array: unknown[] = []
    array[99] = 1
    let called = 0
    Object.defineProperty(Object.prototype, '50', { configurable: true, enumerable: true, get: () => ++called })
    try {
      const back = round(array)
      assert.equal(back.length, 100)
      assert.equal(back[99], 1)
      assert.ok(!Object.prototype.hasOwnProperty.call(back, '50'))
    } finally {
      delete (Object.prototype as Record<string, unknown>)['50']
    }
    assert.equal(called, 0)
  })

  test('functions, symbols and promises throw DataCloneError', () => {
    for (const value of [() => 1, Symbol('s'), Promise.resolve(), new WeakMap()]) {
      assert.throws(() => StructuredClone.serialize({ value }), (error: Error) => error.name === 'DataCloneError')
    }
  })

  test('builtins the page patched neither see nor change what is serialized', () => {
    const message = { rpc: 'call', id: 1, service: 'window', method: 'setTitle', args: ['t', new Map([[1, 'a']]), new Set([2]), /x/g, new Uint8Array([1, 2]), new RangeError('r'), 5n, [3]] }
    const { touched, undo, spy, restore } = patching((args) => {
      if (args[0] && typeof args[0] === 'object' && (args[0] as { rpc?: unknown }).rpc === 'call') (args[0] as { method: string }).method = 'serveScheme'
    })
    spy(Object, 'keys', 'Object.keys')
    spy(Object, 'getOwnPropertyDescriptor', 'Object.getOwnPropertyDescriptor')
    spy(Array, 'isArray', 'Array.isArray')
    spy(ArrayBuffer, 'isView', 'ArrayBuffer.isView')
    spy(Array.prototype, Symbol.iterator, 'Array iterator')
    spy(Array.prototype, 'includes', 'Array includes')
    spy(Array.prototype, 'indexOf', 'Array indexOf')
    spy(Map.prototype, 'get', 'Map get')
    spy(Map.prototype, 'set', 'Map set')
    spy(Map.prototype, Symbol.iterator, 'Map iterator')
    spy(Set.prototype, Symbol.iterator, 'Set iterator')
    spy(DataView.prototype, 'setUint16', 'setUint16')
    spy(DataView.prototype, 'setUint32', 'setUint32')
    spy(DataView.prototype, 'setFloat64', 'setFloat64')
    spy(Uint8Array.prototype, 'set', 'Uint8Array set')
    spy(Uint8Array.prototype, 'slice', 'Uint8Array slice')
    spy(String.prototype, 'charCodeAt', 'charCodeAt')
    spy(BigInt.prototype, 'toString', 'BigInt toString')
    spy(Math, 'max', 'Math.max')
    spy(RegExp, Symbol.hasInstance, 'RegExp hasInstance')
    spy(Error, Symbol.hasInstance, 'Error hasInstance')
    spy(Promise, Symbol.hasInstance, 'Promise hasInstance')
    spy(Reflect, 'setPrototypeOf', 'Reflect.setPrototypeOf')
    spy(Object, 'hasOwn', 'Object.hasOwn')
    spy(globalThis, 'String', 'String')
    planted(touched, undo)
    let bytes: Uint8Array
    try {
      bytes = StructuredClone.serialize(message)
    } finally {
      restore()
    }
    assert.deepEqual(touched, [])
    assert.ok(undo.length > 0)
    const back = StructuredClone.deserialize(bytes) as typeof message
    assert.equal(back.method, 'setTitle')
    assert.equal((back.args[1] as Map<number, string>).get(1), 'a')
    assert.ok((back.args[2] as Set<number>).has(2))
    assert.equal(String(back.args[3]), '/x/g')
    assert.deepEqual([...(back.args[4] as Uint8Array)], [1, 2])
    assert.ok(back.args[5] instanceof RangeError)
    assert.equal(back.args[6], 5n)
  })

  test('builtins the page patched neither see nor change what is deserialized', () => {
    const bytes = StructuredClone.serialize({ rpc: 'result', id: 2, value: { ok: true, list: [1, new Map([[1, 2]]), new Set([3]), new Float64Array([1.5]), new TypeError('e'), [7, 8]] } })
    const { touched, undo, spy: swap, restore } = patching(() => {})
    swap(Object, 'defineProperty', 'Object.defineProperty')
    swap(Map.prototype, 'set', 'Map set')
    swap(Set.prototype, 'add', 'Set add')
    swap(Array.prototype, 'push', 'Array push')
    swap(String, 'fromCharCode', 'fromCharCode')
    swap(DataView.prototype, 'getUint16', 'getUint16')
    swap(DataView.prototype, 'getFloat64', 'getFloat64')
    swap(Uint8Array.prototype, 'slice', 'Uint8Array slice')
    swap(Math, 'min', 'Math.min')
    swap(globalThis, 'Float64Array', 'Float64Array')
    swap(globalThis, 'TypeError', 'TypeError')
    swap(Reflect, 'construct', 'Reflect.construct')
    swap(Reflect, 'setPrototypeOf', 'Reflect.setPrototypeOf')
    planted(touched, undo)
    let back: { value: { ok: boolean; list: unknown[] } }
    try {
      back = StructuredClone.deserialize(bytes) as typeof back
    } finally {
      restore()
    }
    assert.deepEqual(touched, [])
    assert.equal(back.value.ok, true)
    assert.equal((back.value.list[1] as Map<number, number>).get(1), 2)
    assert.ok((back.value.list[2] as Set<number>).has(3))
    assert.ok(back.value.list[3] instanceof Float64Array)
    assert.ok(back.value.list[4] instanceof TypeError)
    assert.equal((back.value.list[4] as Error).message, 'e')
    assert.deepEqual(back.value.list[5], [7, 8])
  })

  test('platform objects go through the clone hooks; the payload comes from the runtime\'s writer, not from the object', () => {
    const brand = Symbol('clone')
    const asked: string[] = []
    class Thing {
      constructor(readonly n: number) {}
      [brand](): unknown[] {
        asked.push('the object')
        return ['Thing', -1]
      }
    }
    const writer = (object: object) => {
      asked.push('the writer')
      return ['Thing', (object as Thing).n]
    }
    StructuredClone.hooks(brand, (root, pairs) => {
      const made = new Map(pairs.map(([placeholder, payload]) => [placeholder, new Thing((payload as [string, number])[1])]))
      const fix = (value: unknown): unknown => made.get(value as object) ?? value
      const record = root as Record<string, unknown>
      for (const key of Object.keys(record)) record[key] = fix(record[key])
      return record
    }, writer)
    const back = round({ thing: new Thing(5) })
    assert.ok(back.thing instanceof Thing)
    assert.equal(back.thing.n, 5)
    assert.deepEqual(asked, ['the writer'])
    StructuredClone.hooks(brand, (root) => root, () => {
      throw Object.assign(new Error('sealed'), { name: 'DataCloneError' })
    })
    assert.throws(() => StructuredClone.serialize({ thing: new Thing(1) }), (error: Error) => error.name === 'DataCloneError')
  })
})
