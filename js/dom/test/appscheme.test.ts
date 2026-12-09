import assert from 'node:assert/strict'
import { test } from 'node:test'
import { page } from './harness.ts'

test('a document at a standard app scheme\'s URL has that URL and origin; relative URLs, history and blob: URLs follow it', async () => {
  using web = await page('<!doctype html><html><body><a id="a" href="/i18n/en.json">x</a></body></html>', { url: 'app://obsidian.md/index.html', schemes: [['app', true]] })
  const seen = web.json(`(() => {
    document.cookie = 'a=1'
    const out = {
      href: location.href, origin: location.origin, windowOrigin: window.origin, url: document.URL, pathname: location.pathname,
      rooted: new URL('/i18n/en.json', location.href).href, link: document.getElementById('a').href, cookie: document.cookie,
      blob: new URL(URL.createObjectURL(new Blob(['x']))).origin,
    }
    history.pushState(null, '', '/vault/note')
    out.pushed = location.href
    try { history.pushState(null, '', 'http://acde.local/x'); out.cross = 'pushed' } catch (e) { out.cross = e.name }
    return out
  })()`)
  assert.deepEqual(seen, {
    href: 'app://obsidian.md/index.html',
    origin: 'app://obsidian.md',
    windowOrigin: 'app://obsidian.md',
    url: 'app://obsidian.md/index.html',
    pathname: '/index.html',
    rooted: 'app://obsidian.md/i18n/en.json',
    link: 'app://obsidian.md/i18n/en.json',
    cookie: '',
    blob: 'app://obsidian.md',
    pushed: 'app://obsidian.md/vault/note',
    cross: 'SecurityError',
  })
})

test('a page navigates to an app scheme\'s URL as to its own, firing navigate; a scheme it does not serve is not followed', async () => {
  using web = await page('<!doctype html><html><body></body></html>', { schemes: [['app', true]] })
  const out: string[] = []
  web.internals.env.navigate = (url) => void out.push(url)
  web.run(`globalThis.kinds = []; navigation.onnavigate = (e) => kinds.push([e.destination.url, e.canIntercept]); location.href = 'app://obsidian.md/index.html'`)
  assert.deepEqual(out, ['app://obsidian.md/index.html'])
  assert.deepEqual(web.json('kinds'), [], 'another origin: no navigate event')
})

test('the app\'s packaged files are another origin\'s to a scheme document: CORS-mode reads fail, no-cors ones are opaque', async () => {
  using web = await page('<!doctype html><html><body></body></html>', { url: 'app://obsidian.md/index.html', schemes: [['app', true]] })
  web.host.assets.set('/pkg.json', '{"secret":1}')
  web.run(`globalThis.out = {}
    fetch('http://acde.local/pkg.json').then((r) => r.text()).then((t) => out.cors = t, (e) => out.cors = e.name)
    fetch('http://acde.local/pkg.json', { mode: 'no-cors' }).then((r) => out.opaque = [r.type, r.status], (e) => out.opaque = e.name)
    try { const x = new XMLHttpRequest(); x.open('GET', 'http://acde.local/pkg.json', false); x.send(); out.xhr = x.responseText } catch (e) { out.xhr = e.name }`)
  await web.wait(5)
  assert.deepEqual(web.json('out'), { xhr: 'NetworkError', cors: 'TypeError', opaque: ['opaque', 0] })
})

test('the home origin\'s document still reads its packaged files', async () => {
  using web = await page('<!doctype html><html><body></body></html>', { schemes: [['app', true]] })
  web.host.assets.set('/pkg.json', '{"own":1}')
  web.run(`globalThis.out = null; fetch('/pkg.json').then((r) => r.json()).then((j) => out = j)`)
  await web.wait(5)
  assert.deepEqual(web.json('out'), { own: 1 })
})

test('a no-cors request redirected onto another origin\'s packaged file is opaque: no status, headers, URL or bytes', async () => {
  const transport = {
    port: 39517,
    request: (_to: unknown, _method: string, _path: string, _headers: unknown, _body: unknown, onEvent: (event: object) => void) => {
      setTimeout(() => {
        onEvent({ type: 'head', status: 302, statusText: 'Found', headers: [['location', 'http://acde.local/pkg.json']] })
        onEvent({ type: 'end' })
      }, 0)
      return 1
    },
    abort: () => {},
  }
  using web = await page('<!doctype html><html><body></body></html>', { url: 'app://obsidian.md/index.html', schemes: [['app', true]] })
  web.host.assets.set('/pkg.json', '{"secret":1}')
  web.run(`globalThis.__transport = ${'null'}`)
  web.context['__t'] = transport
  web.run(`__acdeDom.installBackendTransport(__t)`)
  web.run(`globalThis.out = {}
    fetch('app://obsidian.md/go', { mode: 'no-cors' }).then(async (r) => out.noCors = [r.type, r.status, r.url, [...r.headers].length, (await r.text()).length], (e) => out.noCors = e.name)
    fetch('app://obsidian.md/go').then((r) => r.text()).then((t) => out.cors = t, (e) => out.cors = e.name)`)
  await web.wait(20)
  assert.deepEqual(web.json('out'), { noCors: ['opaque', 0, '', 0, 0], cors: 'TypeError' })
})

test('a page does not navigate to a URL of a scheme that is not standard, or without a host: such a document would have no origin', async () => {
  using web = await page('<!doctype html><html><body></body></html>', { schemes: [['app', true], ['plain', false]] })
  const docs = web.json(`[__acdeDom.appSchemes.documentUrl('app://obsidian.md/x'), __acdeDom.appSchemes.documentUrl('app:///index.html'), __acdeDom.appSchemes.documentUrl('plain://h/x'), __acdeDom.appSchemes.documentUrl('http://acde.local/')]`)
  assert.deepEqual(docs, [true, false, false, false])
})

test('a scheme the runtime refuses is left out at boot; the page still starts with the others', async () => {
  using web = await page('<!doctype html><html><body>up</body></html>', { schemes: [['http', true], ['app', true]] })
  assert.equal(web.json('document.body.textContent'), 'up')
  assert.equal(web.json(`new URL('app://x/').protocol`), 'app:')
  assert.deepEqual(web.host.appSchemes(), [['app', true]])
})
