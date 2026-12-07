import assert from 'node:assert/strict'
import { test } from 'node:test'
import { BeforeClose } from '../../src/app/close.ts'

test('a close can be vetoed and asked again', async () => {
  const close = new BeforeClose()
  assert.equal(await close.wait(async () => false, 3000), false)
  assert.equal(await close.wait(async () => true, 3000), true)
})

test('concurrent requests share the page answer', async () => {
  const close = new BeforeClose()
  const first = close.wait(async () => false, 3000)
  const second = close.wait(async () => assert.fail('a second request reached the page'), 3000)
  assert.equal(first, second)
  assert.equal(await second, false)
})

test('a timeout or lost page still allows closing', async () => {
  const close = new BeforeClose()
  assert.equal(await close.wait(() => new Promise(() => {}), 5), true)
  assert.equal(await close.wait(async () => { throw new Error('page stopped') }, 3000), true)
})

test('ending the launcher releases the wait and ignores a late page answer', async () => {
  const close = new BeforeClose()
  let finish!: (allow: boolean) => void
  const old = close.wait(() => new Promise((resolve) => { finish = resolve }), 3000)
  close.cancel()
  assert.equal(await old, false)

  const next = close.wait(async () => false, 3000)
  finish(true)
  assert.equal(await next, false)
})
