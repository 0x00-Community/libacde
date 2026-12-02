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
  assert.deepEqual(await PageSource.backendPage(answer(true, 'text/html; charset=utf-8'), 'http://acde.local/a.html'), { text: '<p>served</p>', type: 'text/html; charset=utf-8' })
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
