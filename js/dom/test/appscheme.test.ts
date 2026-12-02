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
