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
    fetch: async () => ({ ok, headers: { get: (name: string) => (name === 'content-type' ? type : null) }, text: async () => body }),
  })
  assert.deepEqual(await PageSource.backendPage(answer(true, 'text/html; charset=utf-8'), 'http://acde.local/a.html'), {
    text: '<p>served</p>', type: 'text/html; charset=utf-8', url: 'http://acde.local/a.html',
  })
  assert.equal(await PageSource.backendPage(answer(false, 'text/html'), 'http://acde.local/a.html'), null, 'a 404 leaves the entry (a single-page app route)')
  assert.equal(await PageSource.backendPage(answer(true, 'application/json'), 'http://acde.local/a'), null)
  assert.equal(await PageSource.backendPage(answer(true, null), 'http://acde.local/a'), null)
  const failing = { fetch: async () => Promise.reject(new Error('refused')) }
  assert.equal(await PageSource.backendPage(failing as never, 'http://acde.local/a'), null)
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

test('a document the backend redirected to lives at the address it landed on, if that is the app\'s', async () => {
  const asked: unknown[] = []
  const landing = (url: string, redirected: boolean) => ({
    fetch: async (_url: string, init?: object) => {
      asked.push((init as { headers: Record<string, string> }).headers['acde-document'])
      return { ok: true, url, redirected, headers: { get: () => 'text/html' }, text: async () => '<p>page</p>' }
    },
  })
  const start = 'http://acde.local/__start.html'
  assert.equal((await PageSource.backendPage(landing('http://acde.local/app/page.html?x=1', true), start))?.url, 'http://acde.local/app/page.html?x=1')
  assert.equal((await PageSource.backendPage(landing('http://acde.local/app/page.html', false), start))?.url, start, 'not redirected: the address asked for')
  assert.equal((await PageSource.backendPage(landing('https://example.com/page.html', true), start))?.url, start, 'never another origin')
  assert.equal((await PageSource.backendPage(landing('', true), start))?.url, start)
  assert.deepEqual(asked, ['1', '1', '1', '1'], 'the backend hears that this runtime takes the address a redirect lands on')
  const root = 'http://acde.local/'
  assert.deepEqual(await PageSource.served(landing('http://acde.local/app/page.html', true), root), { text: '<p>page</p>', type: 'text/html', url: 'http://acde.local/app/page.html' })
  assert.equal((await PageSource.served(landing('https://example.com/', true), root)).url, root, 'a server-rendered entry too, never another origin')
  const failing = { fetch: async () => Promise.reject(new Error('refused')) }
  const failed = await PageSource.served(failing as never, root)
  assert.deepEqual([failed.url, failed.text.includes('refused')], [root, true])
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
