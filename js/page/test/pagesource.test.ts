import assert from 'node:assert/strict'
import { test } from 'node:test'
import { PageSource } from '../src/page.ts'
import { bindNatives } from '../src/sys/natives.ts'

function backend(redirects: Record<string, string>) {
  const asked: string[] = [], opened: string[] = [], modes: unknown[] = []
  return {
    asked, opened, modes,
    open: (url: string) => void opened.push(url),
    fetch: async (url: string, init?: object) => {
      asked.push(url)
      modes.push((init as { redirect: string }).redirect)
      const location = redirects[url] ?? null
      const status = location === null ? 200 : 302
      const get = (name: string) => (name === 'location' ? location : name === 'content-type' ? 'text/html' : null)
      return { status, headers: { get }, text: async () => '<p>page</p>' }
    },
  }
}

test('a server-rendered document follows redirects on the app origin itself', async () => {
  const root = 'http://acde.local/'
  const app = backend({ [root]: '/app/page.html' })
  assert.deepEqual(await PageSource.served(app, root), { text: '<p>page</p>', type: 'text/html', url: 'http://acde.local/app/page.html' })
  assert.deepEqual(app.asked, [root, 'http://acde.local/app/page.html'])
  assert.deepEqual(app.modes, ['manual', 'manual'])
  const loop = await PageSource.served(backend({ [root]: '/a', 'http://acde.local/a': '/' }), root)
  assert.equal(loop.text.includes('too many redirects'), true)
  const failing = { fetch: async () => Promise.reject(new Error('refused')), open: () => {} }
  assert.equal((await PageSource.served(failing, root)).text.includes('refused'), true)
  assert.equal((await PageSource.served(failing, root)).url, root)
})

test('a document the backend serves without a redirect keeps the URL it was asked at', async () => {
  const root = 'http://acde.local/'
  assert.equal((await PageSource.served(backend({}), root)).url, root)
})

test('a redirect of the document to another web origin opens it as a link would, and is not fetched under CORS', async () => {
  const go = 'http://acde.local/go'
  const away = backend({ [go]: 'https://example.com/' })
  const served = await PageSource.served(away, go)
  assert.equal(served.text.includes('https://example.com/'), true)
  assert.deepEqual([away.asked, away.opened], [[go], ['https://example.com/']])
})

function packaged(files: readonly string[]) {
  bindNatives({
    host: { logEnabled: () => false },
    sys: { platform: 'linux', argv: [], pid: 1, stat: (path: string) => (files.includes(path) ? { isFile: true } : null) },
  } as never)
  return [{ prefix: '/', dirs: ['/pkg/web'] }]
}

test('a packaged entry asks the backend for a page that is no file of the app, as a browser asks its server', () => {
  const resources = packaged(['/pkg/web/bootstrap.html', '/pkg/web/about.html'])
  const entry = '/bootstrap.html'
  assert.equal(PageSource.fromBackend(entry, 'http://acde.local/accounts/signup/', resources), true)
  assert.equal(PageSource.fromBackend(entry, 'http://acde.local/accounts/signup/?next=/', resources), true)
  assert.equal(PageSource.fromBackend(entry, 'http://acde.local/accounts/', resources), true)
})

test("a packaged entry opens its own files, its own page URL and other origins without the backend", () => {
  const resources = packaged(['/pkg/web/bootstrap.html', '/pkg/web/about.html'])
  const entry = '/bootstrap.html'
  assert.equal(PageSource.fromBackend(entry, 'http://acde.local/bootstrap.html?x=1', resources), false)
  assert.equal(PageSource.fromBackend(entry, 'http://acde.local/', resources), false, "the root of the entry's folder is the entry's page")
  assert.equal(PageSource.fromBackend(entry, 'http://acde.local/about.html', resources), false)
  assert.equal(PageSource.fromBackend(entry, 'https://example.com/accounts/signup/', resources), false)
  assert.equal(PageSource.fromBackend(entry, null, resources), false)
  assert.equal(PageSource.fromBackend(entry, 'not a url', resources), false)
})

test('a backend that has no such page (404) leaves the document to the app entry', async () => {
  const missing = { open: () => {}, fetch: async () => ({ status: 404, headers: { get: () => 'text/html' }, text: async () => 'gone' }) }
  assert.equal(await PageSource.servedIfFound(missing, 'http://acde.local/route'), null)
  const app = backend({ 'http://acde.local/accounts/signup/': '/accounts/signup/step1' })
  assert.deepEqual(await PageSource.servedIfFound(app, 'http://acde.local/accounts/signup/'), {
    text: '<p>page</p>',
    type: 'text/html',
    url: 'http://acde.local/accounts/signup/step1',
  })
})
