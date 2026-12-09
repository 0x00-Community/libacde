import assert from 'node:assert/strict'
import { test } from 'node:test'
import { page } from './harness.ts'

test('crypto.subtle: a native refusal past the realm quota rejects with QuotaExceededError', async () => {
  using web = await page()
  const refusal = () => {
    throw Object.assign(new Error('This realm already has 1024 crypto operations pending'), { code: 'QuotaExceededError' })
  }
  web.host.crypto.digest = refusal
  web.host.crypto.run = refusal
  const result = await web.run<Promise<string>>(`(async () => {
    const why = (p) => p.then(() => 'resolved', (e) => [e instanceof QuotaExceededError, e instanceof DOMException, e.name, e.message])
    return JSON.stringify([
      await why(crypto.subtle.digest('SHA-256', new Uint8Array(4))),
      await why(crypto.subtle.generateKey({ name: 'AES-GCM', length: 128 }, false, ['encrypt'])),
    ])
  })()`)
  const refused = [true, true, 'QuotaExceededError', 'This realm already has 1024 crypto operations pending']
  assert.deepEqual(JSON.parse(result), [refused, refused])
})
