import assert from 'node:assert/strict'
import { test } from 'node:test'
import { createWeb, page } from './harness.ts'

test('base url: the renderer resolves against the document url, and follows pushState / replaceState / traversal', async () => {
  using web = await page('<!doctype html><html><body></body></html>', { url: 'http://acde.local/games/kart/index.html' })
  assert.equal(web.dom.baseUrl, 'http://acde.local/games/kart/index.html')
  web.run('history.pushState(null, "", "levels/2.html")')
  assert.equal(web.dom.baseUrl, 'http://acde.local/games/kart/levels/2.html')
  web.run('history.replaceState(null, "", "/games/other/")')
  assert.equal(web.dom.baseUrl, 'http://acde.local/games/other/')
  web.run('history.back()')
  await web.wait(5)
  assert.equal(web.dom.baseUrl, 'http://acde.local/games/kart/index.html')
})

const BASED = '<!doctype html><html><head><base href="/"><script src="app.js"></script></head><body><img src="assets/logo.svg"></body></html>'

test('base url: <base href> is the base for the renderer, scripts and reflected URLs, also after pushState', async () => {
  using web = createWeb({ url: 'http://acde.local/a/b' })
  web.host.assets.set('/app.js', 'window.ranFrom = document.currentScript.src')
  await web.internals.loadPage(BASED)
  assert.equal(web.dom.baseUrl, 'http://acde.local/')
  assert.equal(web.run('window.ranFrom'), 'http://acde.local/app.js')
  assert.equal(web.run('document.querySelector("img").src'), 'http://acde.local/assets/logo.svg')
  web.run('history.pushState(null, "", "/probe/deep/page")')
  assert.equal(web.dom.baseUrl, 'http://acde.local/')
  assert.equal(web.run('const i = new Image(); i.src = "assets/x.svg"; document.body.append(i); i.src'), 'http://acde.local/assets/x.svg')
})

test('base url: changing, removing and adding <base> moves the base; its own href resolves against the document url', async () => {
  using web = await page('<!doctype html><html><head><base href="sub/"></head><body><a href="x.html"></a></body></html>', { url: 'http://acde.local/a/b' })
  assert.equal(web.dom.baseUrl, 'http://acde.local/a/sub/')
  assert.equal(web.run('document.querySelector("base").href'), 'http://acde.local/a/sub/')
  assert.equal(web.run('document.querySelector("a").href'), 'http://acde.local/a/sub/x.html')
  web.run('document.querySelector("base").href = "/top/"')
  assert.equal(web.dom.baseUrl, 'http://acde.local/top/')
  assert.equal(web.run('document.querySelector("a").href'), 'http://acde.local/top/x.html')
  web.run('document.querySelector("base").remove()')
  assert.equal(web.dom.baseUrl, 'http://acde.local/a/b')
  assert.equal(web.run('document.querySelector("a").href'), 'http://acde.local/a/x.html')
  web.run('const b = document.createElement("base"); b.href = "/c/"; document.head.append(b)')
  assert.equal(web.dom.baseUrl, 'http://acde.local/c/')
  assert.equal(web.run('document.baseURI'), 'http://acde.local/c/')
})

test('base url: fetch, XHR and import maps resolve against <base href>; the page keeps its own origin', async () => {
  using web = createWeb({ url: 'http://acde.local/a/b' })
  web.host.assets.set('/x', 'root').set('/a/x', 'nested')
  const maps: [string, string][][] = []
  Object.assign(web.host, { addImportMap: (imports: [string, string][]) => void maps.push(imports) })
  const map = '<script type="importmap">{"imports":{"lib":"vendor/lib.js"}}</script>'
  await web.internals.loadPage(`<!doctype html><html><head><base href="/">${map}</head><body></body></html>`)
  assert.deepEqual(JSON.parse(JSON.stringify(maps)), [[['lib', 'http://acde.local/vendor/lib.js']]])
  const loaded = await web.run<Promise<string[]>>(`(async () => {
    const fetched = await (await fetch('x')).text()
    const xhr = new XMLHttpRequest()
    xhr.open('GET', 'x')
    const sent = await new Promise((resolve) => { xhr.onload = () => resolve(xhr.responseText); xhr.send() })
    return [fetched, sent]
  })()`)
  assert.deepEqual(JSON.parse(JSON.stringify(loaded)), ['root', 'root'])
  web.run('document.querySelector("base").href = "http://cdn.example/"')
  assert.equal(web.dom.baseUrl, 'http://cdn.example/')
  assert.equal(await web.run<Promise<string>>('fetch("http://acde.local/x").then((r) => r.text())'), 'root')
  assert.equal(web.run('location.origin'), 'http://acde.local')
})
