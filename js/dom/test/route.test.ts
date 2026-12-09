import assert from 'node:assert/strict'
import { test } from 'node:test'
import { bindHost } from '../src/core/host.ts'
import { carriesCookies, installBackendTransport, requestHeaders, crossApp, type BackendTarget } from '../src/core/backend.ts'
import { WebSocket } from '../src/core/net/websocket.ts'
import { net, ownOrigin, route } from '../src/core/net/index.ts'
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
    assert.deepEqual(requestHeaders([['acde-window', '9'], ['x-a', '1'], ['cookie', 'forged=1']], scheme.target, 'app://obsidian.md'), [['host', 'obsidian.md'], ['acde-window', '9'], ['x-a', '1'], ['origin', 'app://obsidian.md']], 'no page cookie; the runtime replaces acde-window and acde-scheme')
    assert.equal(carriesCookies(scheme.target, 'app://obsidian.md', true), false, 'the runtime adds no home cookies to a scheme request')
    assert.equal(carriesCookies(home.target, 'http://acde.local', true), true)
    assert.equal(carriesCookies(home.target, 'http://acde.local', false), false)
    net.base = () => 'https://example.com/'
    assert.deepEqual(route('app://obsidian.md/x', 'GET'), null, 'a document of another site does not reach the app\'s schemes')
  } finally {
    net.base = base
    installBackendTransport(null)
    mock.schemes.length = 0
  }
})

test('a WebSocket to another of the app\'s origins says the document\'s origin, not the target\'s, and carries no home cookies', () => {
  const sent: [unknown, string, [string, string][], boolean][] = []
  installBackendTransport({
    port: 39517,
    websocket: (to: unknown, path: string, headers: [string, string][], _protocols: string[], _on: unknown, withJar: boolean) => (sent.push([to, path, headers, withJar]), 1),
  } as never)
  mock.addAppScheme('app', true)
  const base = net.base
  try {
    net.base = () => 'app://obsidian.md/index.html'
    new WebSocket('ws://acde.local/socket')
    net.base = () => 'http://acde.local/'
    new WebSocket('ws://acde.local/socket')
    const origin = (headers: [string, string][]) => headers.find(([n]) => n === 'origin')?.[1]
    const cookie = (headers: [string, string][]) => headers.find(([n]) => n === 'cookie')?.[1] ?? null
    assert.deepEqual(sent.map(([, , h, withJar]) => [origin(h), cookie(h), withJar]), [['app://obsidian.md', null, false], ['http://localhost', null, true]])
  } finally {
    net.base = base
    installBackendTransport(null)
    mock.schemes.length = 0
  }
})

test('a folder of the app answers with its index, and without its slash it moves to the slash as a static server does', async () => {
  const { fetch } = await import('../src/core/net/index.ts')
  mock.assets.set('/docs/', '<p>docs</p>')
  const base = net.base
  try {
    net.base = () => 'http://acde.local/'
    assert.deepEqual(route('http://acde.local/docs/', 'GET'), { asset: { bytes: new TextEncoder().encode('<p>docs</p>'), type: 'text/html' } })
    const moved = route('http://acde.local/docs?q=1#top', 'GET') as { asset: { moved?: string; type: string } }
    assert.equal(moved.asset.moved, 'http://acde.local/docs/?q=1')
    assert.equal(moved.asset.type, 'text/html')
    assert.equal(route('http://acde.local/gone', 'GET'), null)
    const followed = await fetch('http://acde.local/docs?q=1')
    assert.deepEqual([followed.status, followed.url, followed.redirected, followed.headers.get('content-type'), await followed.text()], [200, 'http://acde.local/docs/?q=1', true, 'text/html', '<p>docs</p>'])
    const manual = await fetch('http://acde.local/docs', { redirect: 'manual' })
    assert.deepEqual([manual.status, manual.type, manual.url], [0, 'opaqueredirect', 'http://acde.local/docs'])
    await assert.rejects(fetch('http://acde.local/docs', { redirect: 'error' }), TypeError)
    const index = await fetch('http://acde.local/docs/')
    assert.deepEqual([index.url, index.redirected, index.headers.get('content-type')], ['http://acde.local/docs/', false, 'text/html'])
  } finally {
    net.base = base
    mock.assets.delete('/docs/')
  }
})

test('an opaque-origin document of the app asks Rust for the app\'s files as another origin, never reads them, and has no backend', () => {
  installBackendTransport({ port: 3000 } as never)
  mock.assets.set('/jz/sbx.js', 'sbx()')
  const { base, opaque } = net
  try {
    net.base = () => 'http://acde.local/jz/sb.html'
    assert.deepEqual(route('http://acde.local/jz/sbx.js', 'GET'), { asset: { bytes: new TextEncoder().encode('sbx()'), type: 'text/javascript' } }, 'the app\'s own document reads its file')
    net.opaque = () => true
    assert.equal(ownOrigin(), 'null')
    assert.deepEqual(route('http://acde.local/jz/sbx.js', 'GET'), { target: { url: 'http://acde.local/jz/sbx.js', origin: 'http://acde.local' } }, 'a request of another origin, which Rust answers')
    assert.deepEqual(route('http://acde.local/api/x', 'POST'), { target: { url: 'http://acde.local/api/x', origin: 'http://acde.local' } }, 'not the app\'s backend')
  } finally {
    Object.assign(net, { base, opaque })
    installBackendTransport(null)
    mock.assets.delete('/jz/sbx.js')
  }
})
