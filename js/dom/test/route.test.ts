import assert from 'node:assert/strict'
import { test } from 'node:test'
import { bindHost } from '../src/core/host.ts'
import { installBackendTransport } from '../src/core/backend.ts'
import { net, route } from '../src/core/net/index.ts'
import { MockHost } from './mock/host.ts'

bindHost({}, new MockHost())

test('a worker run from a blob: URL routes its origin\'s paths to the app\'s backend, as its page does', () => {
  installBackendTransport({ port: 3000 } as never)
  const base = net.base
  try {
    net.base = () => 'blob:http://acde.local/5f0c'
    assert.deepEqual(route('http://acde.local/api/x?y=1', 'GET'), { target: { port: 3000, path: '/api/x?y=1', host: 'localhost' } })
    net.base = () => 'http://acde.local/index.html'
    assert.deepEqual(route('http://acde.local/api/x', 'GET'), { target: { port: 3000, path: '/api/x', host: 'localhost' } })
  } finally {
    net.base = base
    installBackendTransport(null)
  }
})
