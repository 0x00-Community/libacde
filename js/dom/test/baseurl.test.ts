import assert from 'node:assert/strict'
import { test } from 'node:test'
import { callsOf, createWeb, page } from './harness.ts'

test('base url: the renderer has the document url as its document and base url, and follows pushState / replaceState / traversal', async () => {
  using web = await page('<!doctype html><html><body></body></html>', { url: 'http://acde.local/games/kart/index.html' })
  assert.equal(web.dom.baseUrl, 'http://acde.local/games/kart/index.html')
  web.run('history.pushState(null, "", "levels/2.html")')
  assert.equal(web.dom.baseUrl, 'http://acde.local/games/kart/levels/2.html')
  web.run('history.replaceState(null, "", "/games/other/")')
  assert.equal(web.dom.baseUrl, 'http://acde.local/games/other/')
  web.run('history.back()')
  await web.wait(5)
  assert.equal(web.dom.baseUrl, 'http://acde.local/games/kart/index.html')
  assert.equal(web.dom.documentUrl, 'http://acde.local/games/kart/index.html')
})

const BASED = (href: string, body = '') => `<!doctype html><html><head><base href="${href}"></head><body>${body}</body></html>`

test('base url: <base href> is the base of reflected URLs and of what the renderer resolves, after pushState too (#25)', async () => {
  using web = await page(BASED('/'), { url: 'http://acde.local/' })
  const got = web.json<string[]>(`(() => {
    history.pushState(null, '', '/probe/deep/page')
    const i = new Image()
    i.src = 'assets/images/tj-logo.svg?probe=1'
    document.body.appendChild(i)
    const a = document.createElement('a')
    a.href = 'next?x=1#y'
    return [location.pathname, document.baseURI, document.body.baseURI, i.src, a.href, a.pathname]
  })()`)
  assert.deepEqual(got, ['/probe/deep/page', 'http://acde.local/', 'http://acde.local/', 'http://acde.local/assets/images/tj-logo.svg?probe=1', 'http://acde.local/next?x=1#y', '/next'])
  assert.equal(web.dom.baseUrl, 'http://acde.local/', 'the renderer resolves the <img> against the base, not /probe/deep/')
})

test('base url: the base is frozen when the <base> takes effect; a later URL change does not move it, base.href reads against the document URL', async () => {
  using web = await page(BASED('sub/'), { url: 'http://acde.local/app/index.html' })
  assert.equal(web.run('document.baseURI'), 'http://acde.local/app/sub/')
  assert.equal(web.dom.baseUrl, 'http://acde.local/app/sub/')
  web.run('history.pushState(null, "", "/x/y/z")')
  assert.equal(web.dom.documentUrl, 'http://acde.local/x/y/z')
  assert.deepEqual(web.json('[document.baseURI, document.querySelector("base").href, (() => { const i = new Image(); i.src = "p.png"; return i.src })()]'),
    ['http://acde.local/app/sub/', 'http://acde.local/x/y/sub/', 'http://acde.local/app/sub/p.png'])
  assert.equal(web.dom.baseUrl, 'http://acde.local/app/sub/')
})

test('base url: changing, removing and inserting <base> moves the base; data: and javascript: hrefs fall back to the document URL', async () => {
  using web = await page(BASED('/one/'), { url: 'http://acde.local/a/b' })
  const steps = web.json<[string, string][]>(`(() => {
    const out = []
    const at = () => { const i = new Image(); i.src = 'x'; out.push([document.baseURI, i.src]) }
    const base = document.querySelector('base')
    at()
    base.href = '/two/'
    at()
    base.setAttribute('href', 'data:text/html,hi')
    at()
    base.setAttribute('href', 'javascript:void 0')
    at()
    base.setAttribute('href', '/three/')
    const second = document.createElement('base')
    second.href = '/later/'
    document.body.append(second)
    at()
    base.removeAttribute('href')
    at()
    second.remove()
    at()
    document.head.innerHTML = '<base href="/inner/">'
    at()
    document.head.firstChild.remove()
    document.head.insertAdjacentHTML('beforeend', '<base href="/adjacent/">')
    at()
    document.head.firstChild.outerHTML = '<base href="/outer/">'
    at()
    document.head.replaceChildren()
    at()
    return out
  })()`)
  assert.deepEqual(steps, [
    ['http://acde.local/one/', 'http://acde.local/one/x'],
    ['http://acde.local/two/', 'http://acde.local/two/x'],
    ['http://acde.local/a/b', 'http://acde.local/a/x'],
    ['http://acde.local/a/b', 'http://acde.local/a/x'],
    ['http://acde.local/three/', 'http://acde.local/three/x'],
    ['http://acde.local/later/', 'http://acde.local/later/x'],
    ['http://acde.local/a/b', 'http://acde.local/a/x'],
    ['http://acde.local/inner/', 'http://acde.local/inner/x'],
    ['http://acde.local/adjacent/', 'http://acde.local/adjacent/x'],
    ['http://acde.local/outer/', 'http://acde.local/outer/x'],
    ['http://acde.local/a/b', 'http://acde.local/a/x'],
  ])
  assert.equal(web.dom.baseUrl, 'http://acde.local/a/b')
})

test('base url: a <script src> in the page loads against <base href>, as ToolJet\'s index.html at a nested path needs (#25)', async () => {
  using web = createWeb({ url: 'http://acde.local/a/b' })
  web.host.assets.set('/main.js', 'window.ran = "root"')
  web.host.assets.set('/a/main.js', 'window.ran = "nested"')
  await web.internals.loadPage(BASED('/', '<script src="main.js"></script>'))
  await web.wait(5)
  assert.equal(web.run('window.ran'), 'root')
})

test('base url: fetch parses against <base href> but routes by the document\'s origin, even when the base is another origin', async () => {
  using web = createWeb({ url: 'http://acde.local/deep/page' })
  web.host.assets.set('/assets/data.txt', 'root')
  web.host.assets.set('/deep/assets/data.txt', 'nested')
  web.host.assets.set('/own.txt', 'own')
  await web.internals.loadPage(BASED('/'))
  const got = await web.run<Promise<string>>(`(async () => {
    const r = await fetch('assets/data.txt')
    const x = new XMLHttpRequest()
    x.open('GET', 'assets/data.txt', false)
    x.send()
    return JSON.stringify([r.url, await r.text(), new Request('q').url, x.responseText])
  })()`)
  assert.deepEqual(JSON.parse(got), ['http://acde.local/assets/data.txt', 'root', 'http://acde.local/q', 'root'])
  const foreign = await web.run<Promise<string>>(`(async () => {
    document.querySelector('base').href = 'https://cdn.example/lib/'
    const i = new Image()
    i.src = 'logo.png'
    const own = await (await fetch('http://acde.local/own.txt')).text()
    return JSON.stringify([document.baseURI, i.src, new Request('q').url, own, location.origin])
  })()`)
  assert.deepEqual(JSON.parse(foreign), ['https://cdn.example/lib/', 'https://cdn.example/lib/logo.png', 'https://cdn.example/lib/q', 'own', 'http://acde.local'])
  assert.equal(web.dom.baseUrl, 'https://cdn.example/lib/', 'the renderer resolves against a base of another origin too')
  assert.equal(web.dom.documentUrl, 'http://acde.local/deep/page', 'while it still knows the document is on the app\'s origin')
})

test('base url: a new page in the same web starts again from its own URL, without the last page\'s <base>', async () => {
  using web = await page(BASED('/old/'), { url: 'http://acde.local/a/b' })
  assert.equal(web.dom.baseUrl, 'http://acde.local/old/')
  await web.internals.loadPage('<!doctype html><html><head></head><body></body></html>')
  assert.equal(web.run('document.baseURI'), 'http://acde.local/a/b')
  assert.equal(web.dom.baseUrl, 'http://acde.local/a/b')
})

test('base url: links, location, history, navigation.navigate, window.open and import maps parse against <base href>, as in Chrome', async () => {
  using web = createWeb({ url: 'http://acde.local/p/q/index.html?z=1' })
  const maps: unknown[] = []
  ;(web.host as unknown as { addImportMap: (...args: unknown[]) => void }).addImportMap = (...args) => void maps.push(args)
  await web.internals.loadPage(BASED('/b/c?k', '<a id="a" href="#h">a</a><script type="importmap">{"imports":{"x":"./x.js"},"scopes":{"./s/":{"y":"y.js"}}}</script>'))
  const left: string[] = []
  web.internals.env.navigate = (url) => void left.push(url)
  const got = web.json(`(() => {
    const a = document.getElementById('a')
    const out = { link: [a.href, a.search, a.pathname] }
    history.pushState(null, '', 'pushed')
    out.pushed = location.href
    history.replaceState(null, '', '/p/q/index.html?z=1')
    const caught = []
    navigation.addEventListener('navigate', (e) => { caught.push(e.destination.url); e.preventDefault() })
    location.href = 'loc'
    location.assign('assign')
    const r = navigation.navigate('nav')
    r.committed.catch(() => {})
    r.finished.catch(() => {})
    out.caught = caught
    return out
  })()`)
  web.internals.env.open = (url) => {
    left.push(url)
    return { send: () => {}, origin: () => 'null', open: () => false, focus: () => {}, up: () => null, close: () => {}, navigate: () => {} }
  }
  web.run('window.open("opened")')
  assert.deepEqual(got, {
    link: ['http://acde.local/b/c?k#h', '?k', '/b/c'],
    pushed: 'http://acde.local/b/pushed',
    caught: ['http://acde.local/b/loc', 'http://acde.local/b/assign', 'http://acde.local/b/nav'],
  })
  assert.deepEqual(left, ['http://acde.local/b/opened'])
  assert.deepEqual(JSON.parse(JSON.stringify(maps)), [[[['x', 'http://acde.local/b/x.js']], [['http://acde.local/b/s/', [['y', 'http://acde.local/b/y.js']]]]]])
})

test('base url: a <base> leaves through textContent and a Range too; a page whose <base> has no href pays nothing per mutation', async () => {
  using web = await page(BASED('/one/'), { url: 'http://acde.local/a/b' })
  assert.deepEqual(web.json(`(() => {
    const out = [document.baseURI]
    document.head.textContent = ''
    out.push(document.baseURI)
    document.head.innerHTML = '<base href="/two/">'
    out.push(document.baseURI)
    const range = document.createRange()
    range.selectNodeContents(document.head)
    range.deleteContents()
    out.push(document.baseURI)
    return out
  })()`), ['http://acde.local/one/', 'http://acde.local/a/b', 'http://acde.local/two/', 'http://acde.local/a/b'])
  assert.equal(web.dom.baseUrl, 'http://acde.local/a/b')

  using plain = await page('<!doctype html><html><head><base target="_blank"></head><body></body></html>')
  const calls = callsOf(plain, 'for (let i = 0; i < 20; i++) document.body.appendChild(document.createElement("div")); document.createElement("base").target = "x"')
  assert.equal(calls.get('querySelector') ?? 0, 0)
})
