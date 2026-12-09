import assert from 'node:assert/strict'
import { test } from 'node:test'
import { PageSource, type AppFiles } from '../src/page.ts'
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
  bindNatives({ host: { logEnabled: () => false }, sys: { platform: 'linux' } } as never)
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
  assert.equal(await PageSource.backendPage(landing('https://example.com/page.html', true), start), null, 'never a document of another origin')
  assert.equal((await PageSource.backendPage(landing('', true), start))?.url, start)
  assert.deepEqual(asked, ['1', '1', '1', '1'], 'the backend hears that this runtime takes the address a redirect lands on')
  const root = 'http://acde.local/'
  assert.deepEqual(await PageSource.served(landing('http://acde.local/app/page.html', true), root), { text: '<p>page</p>', type: 'text/html', url: 'http://acde.local/app/page.html', posted: false })
  const elsewhere = await PageSource.served(landing('https://example.com/', true), root)
  assert.deepEqual([elsewhere.url, elsewhere.text.includes('<p>page</p>'), elsewhere.text.includes('https://example.com')], [root, false, true], 'a server-rendered entry too: never another origin\'s document under the app\'s address')
  const failing = { fetch: async () => Promise.reject(new Error('refused')) }
  const failed = await PageSource.served(failing as never, root)
  assert.deepEqual([failed.url, failed.text.includes('refused')], [root, true])
})

test('the address a redirect landed on is one of the app\'s HTML files, or not', () => {
  const resources = served(['/index.html', '/sub/page.htm'])
  assert.equal(PageSource.htmlFile('http://acde.local/index.html?x=1#y', resources), '/index.html')
  assert.equal(PageSource.htmlFile('http://acde.local/sub/page.htm', resources), '/sub/page.htm')
  assert.equal(PageSource.htmlFile('http://acde.local/gone.html', resources), null)
  assert.equal(PageSource.htmlFile('http://acde.local/__acde_electron/protocol/app/~x/page.html', resources), null)
  assert.equal(PageSource.htmlFile('http://acde.local/', resources), null)
  assert.equal(PageSource.htmlFile('https://example.com/index.html', resources), null)
})

function served(paths: readonly string[]): AppFiles {
  const files = new Map(paths.map((path) => [`http://acde.local${path}`, new TextEncoder().encode(`<p>${path}</p>`)]))
  return PageSource.files((url) => files.get(url) ?? null, (bytes) => new TextDecoder().decode(bytes))
}

test('the app\'s files are read by path of its origin, and only by such a path', () => {
  const asked: string[] = []
  const files = PageSource.files((url) => (asked.push(url), url === 'http://acde.local/docs/a%20b.html' ? new TextEncoder().encode('<p>a b</p>') : null), (bytes) => new TextDecoder().decode(bytes))
  assert.equal(files.text('/docs/a%20b.html'), '<p>a b</p>')
  assert.equal(files.has('/docs/gone.html'), false)
  assert.equal(files.text('//example.com/x.html'), null)
  assert.equal(files.text('x.html'), null)
  assert.equal(PageSource.html('/docs/a%20b.html', files), '<p>a b</p>')
  assert.throws(() => PageSource.html('/docs/gone.html', files), /not a file of the installed packages' assets/)
  assert.deepEqual(asked, ['http://acde.local/docs/a%20b.html', 'http://acde.local/docs/gone.html', 'http://acde.local/docs/a%20b.html', 'http://acde.local/docs/gone.html'])
})

function poster(answers: Record<string, { status: number; location?: string; type?: string; text?: string }>) {
  const requests: { url: string; method: string; type: string | null; body: string | null }[] = []
  return {
    requests,
    open: () => {},
    fetch: async (url: string, init?: object) => {
      const { method, headers, body } = init as { method?: string; headers: Record<string, string>; body?: Uint8Array }
      requests.push({ url, method: method ?? 'GET', type: headers['content-type'] ?? null, body: body ? new TextDecoder().decode(body) : null })
      const answer = answers[`${method ?? 'GET'} ${url}`] ?? { status: 404, text: 'missing' }
      const get = (name: string) => (name === 'location' ? (answer.location ?? null) : name === 'content-type' ? (answer.type ?? 'text/html') : null)
      return { ok: answer.status < 300, status: answer.status, headers: { get }, text: async () => answer.text ?? '' }
    },
  }
}

test('a form POST asks for the document with its body; 303, 301 and 302 turn it into a GET, 307 and 308 keep it', async () => {
  const post = { body: new TextEncoder().encode('a=1&b=%0D%0A'), type: 'application/x-www-form-urlencoded' }
  const at = 'http://acde.local/submit'
  const done = 'http://acde.local/done'
  const answered = poster({ [`POST ${at}`]: { status: 200, text: '<p>thanks</p>' } })
  assert.deepEqual(await PageSource.served(answered, at, post), { text: '<p>thanks</p>', type: 'text/html', url: at, posted: true })
  assert.deepEqual(answered.requests, [{ url: at, method: 'POST', type: post.type, body: 'a=1&b=%0D%0A' }])
  for (const status of [301, 302, 303]) {
    const app = poster({ [`POST ${at}`]: { status, location: '/done' }, [`GET ${done}`]: { status: 200, text: '<p>done</p>' } })
    const page = await PageSource.served(app, at, post)
    assert.deepEqual([page.url, page.text, page.posted], [done, '<p>done</p>', false], `${status}`)
    assert.deepEqual(app.requests.map((r) => [r.method, r.type, r.body]), [['POST', post.type, 'a=1&b=%0D%0A'], ['GET', null, null]], `${status}`)
  }
  for (const status of [307, 308]) {
    const app = poster({ [`POST ${at}`]: { status, location: '/done' }, [`POST ${done}`]: { status: 200, text: '<p>kept</p>' } })
    const page = await PageSource.served(app, at, post)
    assert.deepEqual([page.url, page.text, page.posted], [done, '<p>kept</p>', true], `${status}`)
    assert.deepEqual(app.requests.map((r) => [r.method, r.body]), [['POST', 'a=1&b=%0D%0A'], ['POST', 'a=1&b=%0D%0A']], `${status}`)
  }
  const refused = poster({ [`POST ${at}`]: { status: 500, text: '<p>broken</p>' } })
  assert.deepEqual((await PageSource.served(refused, at, post)).text, '<p>broken</p>', 'an error answer is the document, as in a browser')
  const failing = { fetch: async () => Promise.reject(new Error('no backend')), open: () => {} }
  const failed = await PageSource.served(failing, at, post)
  assert.deepEqual([failed.text.includes('no backend'), failed.posted], [true, true], 'a POST that could not be sent shows why, and a reload tries it again')
})

test('a window\'s document is the file at its address, a folder\'s index (moving to the slash), or the app\'s fallback', () => {
  const resources = served(['/index.html', '/404.html', '/docs/index.html', '/old/index.htm', '/docs/page.html'])
  assert.deepEqual(PageSource.located('http://acde.local/docs/', resources), { path: '/docs/index.html', url: 'http://acde.local/docs/' })
  assert.deepEqual(PageSource.located('http://acde.local/docs?x=1#y', resources), { path: '/docs/index.html', url: 'http://acde.local/docs/?x=1#y' })
  assert.deepEqual(PageSource.located('http://acde.local/old/', resources), { path: '/old/index.htm', url: 'http://acde.local/old/' })
  assert.deepEqual(PageSource.located('http://acde.local/', resources), { path: '/index.html', url: 'http://acde.local/' })
  assert.deepEqual(PageSource.located('http://acde.local/docs/page.html', resources), { path: '/docs/page.html', url: 'http://acde.local/docs/page.html' })
  assert.equal(PageSource.located('http://acde.local/notes/42', resources), null)
  assert.equal(PageSource.located('http://acde.local/docs/gone.html', resources), null)
  assert.equal(PageSource.located('https://example.com/docs/', resources), null)
  const app = { entry: '/app/x/index.html' }
  assert.equal(PageSource.htmlFor(app, 'http://acde.local/docs', resources), '/docs/index.html')
  assert.equal(PageSource.htmlFor(app, 'http://acde.local/notes/42', resources), '/app/x/index.html', 'no fallback declared: the entry')
  assert.equal(PageSource.htmlFor({ ...app, fallback: '/app/x/404.html' }, 'http://acde.local/notes/42', resources), '/app/x/404.html')
  assert.equal(PageSource.htmlFor({ ...app, fallback: null }, null, resources), '/app/x/index.html')
})
