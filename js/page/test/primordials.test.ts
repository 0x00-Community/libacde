import assert from 'node:assert/strict'
import { test } from 'node:test'
import type { NativeSurface } from '../src/native.ts'
import { bare, callOn } from '../src/primordials.ts'
import { PageZoom, zoomedSurface } from '../src/zoom.ts'

test('a native method called through callOn does not go through the page\'s Function.prototype.call, apply or bind', () => {
  const native = { scale: 3, times(this: { scale: number }, x: number): number { return this.scale * x } }
  const seen: unknown[] = []
  const saved = { call: Function.prototype.call, apply: Function.prototype.apply, bind: Function.prototype.bind }
  const spy = (name: 'call' | 'apply' | 'bind') =>
    function (this: unknown, ...args: unknown[]) {
      seen.push([name, ...args])
      return Reflect.apply(saved[name], this, args)
    }
  Function.prototype.call = spy('call') as never
  Function.prototype.apply = spy('apply') as never
  Function.prototype.bind = spy('bind') as never
  let result: number
  try {
    result = callOn(native, native.times, 7)
  } finally {
    Object.assign(Function.prototype, saved)
  }
  assert.equal(result, 21)
  assert.deepEqual(seen, [])
})

test('the objects the glue builds around natives have no prototype, so a getter planted on Object.prototype never sees them', () => {
  const surface = { requestFrame() {}, setGrabHint() {}, setBackdrop() {} } as unknown as NativeSurface
  const wrapped = zoomedSurface(surface, new PageZoom())
  const caught: unknown[] = []
  Object.defineProperty(Object.prototype, 'plantedMember', { configurable: true, get() { caught.push(this) } })
  try {
    assert.equal((wrapped as unknown as Record<string, unknown>)['plantedMember'], undefined)
    assert.equal((bare({ a: 1 }) as Record<string, unknown>)['plantedMember'], undefined)
  } finally {
    delete (Object.prototype as Record<string, unknown>)['plantedMember']
  }
  assert.equal(Object.getPrototypeOf(wrapped), null)
  assert.deepEqual(caught, [])
})
