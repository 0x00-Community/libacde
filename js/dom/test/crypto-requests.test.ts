import assert from 'node:assert/strict'
import { test } from 'node:test'
import { page } from './harness.ts'

test('crypto.subtle.generateKey: an RSA key asks the native for the hash it will be bound to', async () => {
  using web = await page()
  const asked: unknown[] = []
  web.host.crypto.run = (op: string, request: Record<string, unknown>) => {
    asked.push([op, request.alg, request.hash])
    throw Object.assign(new Error('stop here'), { code: 'OperationError' })
  }
  await web.run<Promise<string>>(`(async () => {
    const exponent = new Uint8Array([1, 0, 1])
    for (const [name, usages] of [['RSA-OAEP', ['encrypt']], ['RSA-PSS', ['sign']], ['RSASSA-PKCS1-v1_5', ['sign']]]) {
      await crypto.subtle.generateKey({ name, modulusLength: 1024, publicExponent: exponent, hash: 'SHA-384' }, false, usages).catch(() => {})
    }
    return 'asked'
  })()`)
  assert.deepEqual(asked, [
    ['generate', 'RSA-OAEP', 'SHA-384'],
    ['generate', 'RSA-PSS', 'SHA-384'],
    ['generate', 'RSASSA-PKCS1-v1_5', 'SHA-384'],
  ])
})
