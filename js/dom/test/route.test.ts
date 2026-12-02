import assert from 'node:assert/strict'
import { test } from 'node:test'
import { bindHost } from '../src/core/host.ts'
import { cookies, installBackendTransport, requestHeaders, crossApp, type BackendTarget } from '../src/core/backend.ts'
import { WebSocket } from '../src/core/net/websocket.ts'
import { net, route } from '../src/core/net/index.ts'
import { MockHost } from './mock/host.ts'

const mock = new MockHost()
bindHost({}, mock)

test('a worker run from a blob: URL routes its origin\'s paths to the app\'s backend, as its page does', () => {
  installBackendTransport({ port: 3000 } as never)
  const base = net.base
  try {
    net.base = () => 'blob:http://acde.local/5f0c'
    assert.deepEqual(route('http://acde.local/api/x?y=1', 'GET'), { target: { port: 3000, path: '/api/x?y=1', host: 'localhost', origin: 'http://acde.local' } })
    net.base = () => 'http://acde.local/index.html'
    assert.deepEqual(route('http://acde.local/api/x', 'GET'), { target: { port: 3000, path: '/api/x', host: 'localhost', origin: 'http://acde.local' } })
  } finally {
    net.base = base
    installBackendTransport(null)
  }
})

test('an app scheme\'s URLs go to the app\'s backend whole, from its documents and the home origin\'s; CORS between the origins', () => {
  installBackendTransport({ port: 39517 } as never)
  mock.addAppScheme('app', true)
  const base = net.base
  try {
    net.base = () => 'app://obsidian.md/index.html'
    assert.deepEqual(route('app://obsidian.md/i18n/en.json#x', 'GET'), { target: { port: 39517, path: 'app://obsidian.md/i18n/en.json', host: 'obsidian.md', origin: 'app://obsidian.md', scheme: true } })
    const home = route('http://acde.local/__acde_electron/rpc', 'POST') as { target: BackendTarget }
    assert.deepEqual(home, { target: { port: 39517, path: '/__acde_electron/rpc', host: 'localhost', origin: 'http://acde.local' } }, 'the home origin is the app\'s, not the network, from a scheme document')
    assert.equal(crossApp(home.target, 'app://obsidian.md'), true, 'and another origin: CORS applies')
    assert.equal(route('other://x/y', 'GET'), null, 'a scheme the app does not serve goes nowhere')
    net.base = () => 'http://acde.local/'
    const scheme = route('app://obsidian.md/x', 'GET') as { target: BackendTarget }
    assert.equal(crossApp(scheme.target, 'http://acde.local'), true)
    assert.equal(crossApp(scheme.target, 'app://obsidian.md'), false)
    assert.deepEqual(requestHeaders([['acde-window', '9'], ['x-a', '1']], scheme.target, { origin: 'app://obsidian.md', cookies: true }), [['host', 'obsidian.md'], ['acde-window', '9'], ['x-a', '1'], ['origin', 'app://obsidian.md']], 'no home cookies; the runtime replaces acde-window and acde-scheme')
    net.base = () => 'https://example.com/'
    assert.deepEqual(route('app://obsidian.md/x', 'GET'), null, 'a document of another site does not reach the app\'s schemes')
  } finally {
    net.base = base
    installBackendTransport(null)
    mock.schemes.length = 0
  }
})

test('a WebSocket to another of the app\'s origins says the document\'s origin, not the target\'s, and carries no home cookies', () => {
  const sent: [unknown, string, [string, string][]][] = []
  installBackendTransport({ port: 39517, websocket: (to: unknown, path: string, headers: [string, string][]) => (sent.push([to, path, headers]), 1) } as never)
  mock.addAppScheme('app', true)
  cookies.store('sid=home', '/')
  const base = net.base
  try {
    net.base = () => 'app://obsidian.md/index.html'
    new WebSocket('ws://acde.local/socket')
    net.base = () => 'http://acde.local/'
    new WebSocket('ws://acde.local/socket')
    const origin = (headers: [string, string][]) => headers.find(([n]) => n === 'origin')?.[1]
    const cookie = (headers: [string, string][]) => headers.find(([n]) => n === 'cookie')?.[1] ?? null
    assert.deepEqual(sent.map(([, , h]) => [origin(h), cookie(h)]), [['app://obsidian.md', null], ['http://localhost', 'sid=home']])
  } finally {
    net.base = base
    installBackendTransport(null)
    mock.schemes.length = 0
    cookies.jar.clear()
  }
})
