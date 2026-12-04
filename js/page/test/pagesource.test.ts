import assert from 'node:assert/strict'
import { test } from 'node:test'
import { PageSource } from '../src/page.ts'
import { bindNatives } from '../src/sys/natives.ts'

const assets = new Set(['http://acde.local/boot/page.html'])
const isAsset = (url: string) => assets.has(url)

test('a window asks the backend for a page URL of the app that is not an asset file', () => {
  assert.equal(PageSource.fromBackend('http://acde.local/protocol/app/~x/workbench.html', isAsset), true)
  assert.equal(PageSource.fromBackend('http://acde.local/route/inside?x=1', isAsset), true)
  assert.equal(PageSource.fromBackend('http://acde.local/boot/page.html?x=1#y', isAsset), false, 'an asset file loads from the package')
  assert.equal(PageSource.fromBackend('http://acde.local/', isAsset), false, 'the root is the entry')
  assert.equal(PageSource.fromBackend('https://example.com/a.html', isAsset), false)
  assert.equal(PageSource.fromBackend(null, isAsset), false)
  assert.equal(PageSource.fromBackend('not a url', isAsset), false)
})
test('the backend\'s document counts only when it is a successful HTML answer', async () => {
  const answer = (ok: boolean, type: string | null, body = '<p>served</p>') => ({
    fetch: async () => ({ ok, status: ok ? 200 : 404, headers: { get: (name: string) => (name === 'content-type' ? type : null) }, text: async () => body }),
    open: () => {},
  })
  assert.deepEqual(await PageSource.backendPage(answer(true, 'text/html; charset=utf-8'), 'http://acde.local/a.html'), {
    text: '<p>served</p>', type: 'text/html; charset=utf-8', url: 'http://acde.local/a.html',
  })
  assert.equal(await PageSource.backendPage(answer(false, 'text/html'), 'http://acde.local/a.html'), null, 'a 404 leaves the entry (a single-page app route)')
  assert.equal(await PageSource.backendPage(answer(true, 'application/json'), 'http://acde.local/a'), null)
  assert.equal(await PageSource.backendPage(answer(true, null), 'http://acde.local/a'), null)
  const failing = { fetch: async () => Promise.reject(new Error('refused')), open: () => {} }
  assert.equal(await PageSource.backendPage(failing, 'http://acde.local/a'), null)
})

test('a page rooted at its app keeps the app\'s own dot folders under its root, and nothing else moves', () => {
  bindNatives({ host: { logEnabled: () => false }, sys: { platform: 'linux', argv: [], pid: 1 } } as never)
  const resources = [
    { prefix: '/app/notes/', dirs: ['/pkg/web'] },
    { prefix: '/app/notes/.webpack/', dirs: ['/pkg/web/.webpack'] },
    { prefix: '/app/notes/backend/', dirs: ['/pkg/backend'] },
    { prefix: '/app/other/.webpack/', dirs: ['/other/.webpack'] },
  ]
  assert.deepEqual(PageSource.rooted('/app/notes/__acde_electron/boot.html', resources), [
    { prefix: '/', dirs: ['/pkg/web'] },
    { prefix: '/.webpack/', dirs: ['/pkg/web/.webpack'] },
    ...resources,
  ])
})

function backend(redirects: Record<string, string>) {
  const asked: string[] = [], opened: string[] = [], sent: unknown[] = []
  return {
    asked, opened, sent,
    open: (url: string) => void opened.push(url),
    fetch: async (url: string, init?: object) => {
      const { headers, redirect } = init as { headers: Record<string, string>; redirect: string }
      asked.push(url)
      sent.push([headers['acde-document'], redirect])
      const location = redirects[url] ?? null
      const status = location === null ? 200 : 302
      const get = (name: string) => (name === 'location' ? location : name === 'content-type' ? 'text/html' : null)
      return { ok: status === 200, status, headers: { get }, text: async () => '<p>page</p>' }
    },
  }
}

test('a document the backend redirected to lives at the address it landed on, if that is the app\'s', async () => {
  const start = 'http://acde.local/__start.html'
  const app = backend({ [start]: '/app/page.html?x=1' })
  assert.equal((await PageSource.backendPage(app, start))?.url, 'http://acde.local/app/page.html?x=1')
  assert.deepEqual(app.asked, [start, 'http://acde.local/app/page.html?x=1'])
  assert.deepEqual(app.sent, [['1', 'manual'], ['1', 'manual']], 'the backend hears that this runtime takes the address a redirect lands on')
  assert.equal((await PageSource.backendPage(backend({}), start))?.url, start, 'not redirected: the address asked for')
  const root = 'http://acde.local/'
  const page = 'http://acde.local/app/page.html'
  assert.deepEqual(await PageSource.served(backend({ [root]: page }), root), { text: '<p>page</p>', type: 'text/html', url: page })
  const failing = { fetch: async () => Promise.reject(new Error('refused')), open: () => {} }
  const failed = await PageSource.served(failing, root)
  assert.deepEqual([failed.url, failed.text.includes('refused')], [root, true])
  const loop = await PageSource.served(backend({ [root]: '/a', 'http://acde.local/a': '/' }), root)
  assert.equal(loop.text.includes('too many redirects'), true)
})

test('a redirect of the document to another web origin opens it as a link would, and is not fetched under CORS', async () => {
  const go = 'http://acde.local/go'
  const away = backend({ [go]: 'https://example.com/' })
  const served = await PageSource.served(away, go)
  assert.equal(served.url, go)
  assert.equal(served.text.includes('https://example.com/'), true)
  assert.deepEqual([away.asked, away.opened], [[go], ['https://example.com/']])
  const routed = backend({ [go]: 'https://example.com/' })
  assert.equal(await PageSource.backendPage(routed, go), null, 'the window keeps its entry')
  assert.deepEqual([routed.asked, routed.opened], [[go], ['https://example.com/']])
})

test('the address a redirect landed on is one of the app\'s HTML files, or not', () => {
  const files = new Set(['/pkg/web/index.html', '/pkg/web/sub/page.htm'])
  bindNatives({
    host: { logEnabled: () => false },
    sys: { platform: 'linux', argv: [], pid: 1, stat: (path: string) => (files.has(path) ? { isFile: true, isDirectory: false } : null) },
  } as never)
  const resources = [{ prefix: '/', dirs: ['/pkg/web'] }]
  assert.equal(PageSource.htmlFile('http://acde.local/index.html?x=1#y', resources), '/index.html')
  assert.equal(PageSource.htmlFile('http://acde.local/sub/page.htm', resources), '/sub/page.htm')
  assert.equal(PageSource.htmlFile('http://acde.local/gone.html', resources), null)
  assert.equal(PageSource.htmlFile('http://acde.local/__acde_electron/protocol/app/~x/page.html', resources), null)
  assert.equal(PageSource.htmlFile('http://acde.local/', resources), null)
  assert.equal(PageSource.htmlFile('https://example.com/index.html', resources), null)
})
