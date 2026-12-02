import assert from 'node:assert/strict'
import { test } from 'node:test'
import type { SessionHandoff } from '../src/dom/navigation.ts'
import { page } from './harness.ts'

const PAGE = '<!doctype html><html><body><a id="frag" href="#part">to part</a><a id="away" href="/other.html">away</a><div style="height:3000px"></div><h2 id="part">Part</h2></body></html>'

function leaves(web: Awaited<ReturnType<typeof page>>): { url: string; target: string; session?: SessionHandoff }[] {
  const out: { url: string; target: string; session?: SessionHandoff }[] = []
  web.internals.env.navigate = (url, target, session) => void out.push({ url, target, ...(session && { session }) })
  web.internals.env.reload = (session) => void out.push({ url: 'reload', target: '', ...(session && { session }) })
  return out
}

test('navigation: the interfaces, the current entry and its key / id / index', async () => {
  using web = await page(PAGE)
  const shape = web.json(`(() => ({
    names: ['Navigation', 'NavigationHistoryEntry', 'NavigateEvent', 'NavigationDestination', 'NavigationTransition', 'NavigationActivation', 'NavigationCurrentEntryChangeEvent', 'NavigationPrecommitController'].map((n) => typeof window[n]),
    same: window.navigation === navigation && navigation instanceof Navigation && navigation instanceof EventTarget,
    url: navigation.currentEntry.url,
    index: navigation.currentEntry.index,
    keyed: navigation.currentEntry.key.length > 0 && navigation.currentEntry.id.length > 0,
    sameDocument: navigation.currentEntry.sameDocument,
    count: navigation.entries().length,
    back: navigation.canGoBack,
    forward: navigation.canGoForward,
    transition: navigation.transition,
    activation: [navigation.activation.navigationType, navigation.activation.from, navigation.activation.entry === navigation.currentEntry],
    illegal: (() => { try { new NavigationHistoryEntry(); return 'made' } catch (e) { return e.name } })(),
    handlers: ['onnavigate', 'onnavigatesuccess', 'onnavigateerror', 'oncurrententrychange'].every((n) => n in navigation),
  }))()`)
  assert.deepEqual(shape, {
    names: Array(8).fill('function'),
    same: true,
    url: 'http://acde.local/',
    index: 0,
    keyed: true,
    sameDocument: true,
    count: 1,
    back: false,
    forward: false,
    transition: null,
    activation: ['push', null, true],
    illegal: 'TypeError',
    handlers: true,
  })
})

test('navigation: a fragment link fires navigate (same document, hashChange, user initiated), then currententrychange and navigatesuccess', async () => {
  using web = await page(PAGE)
  web.run(`globalThis.log = []
    const first = navigation.currentEntry
    navigation.addEventListener('navigate', (e) => log.push(['navigate', e.navigationType, e.destination.url, e.destination.sameDocument, e.hashChange, e.canIntercept, e.cancelable, e.userInitiated, e.sourceElement?.id ?? null]))
    navigation.addEventListener('currententrychange', (e) => log.push(['change', e.navigationType, e.from === first, navigation.currentEntry.index]))
    navigation.addEventListener('navigatesuccess', () => log.push(['success', location.hash]))
    addEventListener('hashchange', () => log.push(['hashchange']))
    document.getElementById('frag').dispatchEvent(new MouseEvent('click', { bubbles: true, cancelable: true }))`)
  await web.wait(5)
  assert.deepEqual(web.json('log'), [
    ['navigate', 'push', 'http://acde.local/#part', true, true, true, true, false, 'frag'],
    ['change', 'push', true, 1],
    ['success', '#part'],
    ['hashchange'],
  ])
  assert.deepEqual(web.json('[history.length, navigation.entries().length, navigation.canGoBack]'), [2, 2, true])
})

test('navigation: preventDefault() keeps the page; a cross-document navigation the page does not cancel goes to the host with the history', async () => {
  using web = await page(PAGE)
  const out = leaves(web)
  web.run(`globalThis.errors = []
    navigation.onnavigateerror = (e) => errors.push(e.error.name)
    navigation.addEventListener('navigate', (e) => { if (e.destination.url.endsWith('/blocked.html')) e.preventDefault() })
    location.href = '/blocked.html'`)
  assert.equal(out.length, 0)
  assert.deepEqual(web.json('[location.href, errors]'), ['http://acde.local/', ['AbortError']])
  web.run(`location.href = '/next.html'`)
  assert.equal(out.length, 1)
  assert.equal(out[0]!.url, 'http://acde.local/next.html')
  assert.equal(out[0]!.target, '_self')
  const session = out[0]!.session!
  assert.equal(session.type, 'push')
  assert.equal(session.index, 1)
  assert.deepEqual(JSON.parse(JSON.stringify(session.entries.map((e) => e.url))), ['http://acde.local/', 'http://acde.local/next.html'])
  assert.equal(session.from?.url, 'http://acde.local/')
})

test('navigation: a navigation the user agent starts (acde:window load) fires no navigate event and cannot be cancelled', async () => {
  using web = await page(PAGE)
  const out = leaves(web)
  web.run(`globalThis.seen = 0; navigation.onnavigate = (e) => { seen++; e.preventDefault() }`)
  web.internals.userAgentNavigate('http://acde.local/index.html', 'replace')
  assert.equal(web.run('seen'), 0)
  assert.deepEqual(out.map((o) => [o.url, o.session?.type, o.session?.entries.length]), [['http://acde.local/index.html', 'replace', 1]])
  web.internals.userAgentNavigate(null, 'replace')
  assert.equal(web.run('seen'), 0)
  assert.equal(out[1]!.url, 'reload')
  web.run(`location.reload()`)
  assert.equal(web.run('seen'), 1, 'a reload the page asks for is a navigate event it may cancel')
  assert.equal(out.length, 2)
})

test('navigation: navigate() with intercept() changes the URL in place; committed and finished resolve, the transition follows', async () => {
  using web = await page(PAGE)
  const out = leaves(web)
  web.run(`globalThis.log = []
    navigation.addEventListener('navigate', (e) => e.intercept({ handler: async () => { log.push(['handler', location.pathname, navigation.transition?.navigationType, navigation.transition?.from.index]); await new Promise((r) => setTimeout(r, 1)) } }))
    navigation.addEventListener('navigatesuccess', () => log.push(['success', navigation.transition?.navigationType]))
    navigation.transition?.finished.then(() => log.push(['transition finished', navigation.transition]))
    const result = navigation.navigate('/app/page?x=1', { state: { n: 1 }, info: 'hi' })
    result.committed.then((entry) => log.push(['committed', entry.url, entry.getState().n]))
    result.finished.then((entry) => log.push(['finished', entry === navigation.currentEntry, history.length]))`)
  await web.wait(20)
  assert.equal(out.length, 0)
  assert.deepEqual(web.json('log'), [
    ['handler', '/app/page', 'push', 0],
    ['committed', 'http://acde.local/app/page?x=1', 1],
    ['success', 'push'],
    ['finished', true, 2],
  ])
})

test('navigation: a rejected handler fires navigateerror and rejects finished; a newer navigation aborts the older one', async () => {
  using web = await page(PAGE)
  web.run(`globalThis.log = []
    navigation.addEventListener('navigate', (e) => {
      const url = e.destination.url
      e.intercept({ handler: () => url.endsWith('/bad') ? Promise.reject(new TypeError('nope')) : new Promise((r) => setTimeout(r, 50)) })
      e.signal.onabort = () => log.push(['aborted', new URL(url).pathname])
    })
    navigation.onnavigateerror = (e) => log.push(['error', e.error.name, e.message])
    navigation.navigate('/bad').finished.catch((e) => log.push(['bad finished', e.name]))
    const slow = navigation.navigate('/slow')
    slow.finished.catch((e) => log.push(['slow finished', e.name]))
    navigation.navigate('/fast')`)
  await web.wait(80)
  assert.deepEqual(web.json('log'), [
    ['aborted', '/bad'],
    ['error', 'AbortError', 'Navigation was aborted'],
    ['aborted', '/slow'],
    ['error', 'AbortError', 'Navigation was aborted'],
    ['bad finished', 'AbortError'],
    ['slow finished', 'AbortError'],
  ])
  assert.equal(web.run('location.pathname'), '/fast')
})

test('navigation: back() / forward() / traverseTo() within a document fire traverse navigates and popstate; getState and updateCurrentEntry', async () => {
  using web = await page(PAGE)
  web.run(`history.pushState({ a: 1 }, '', '/one'); navigation.addEventListener('navigate', (e) => e.intercept(), { once: true }); navigation.navigate('/two', { state: 'two' })`)
  await web.wait(5)
  web.run(`globalThis.log = []
    navigation.addEventListener('navigate', (e) => log.push(['navigate', e.navigationType, e.destination.url, e.destination.index, e.cancelable]))
    addEventListener('popstate', (e) => log.push(['popstate', JSON.stringify(e.state)]))
    globalThis.r = navigation.back()`)
  await web.wait(5)
  assert.deepEqual(web.json('[log, location.pathname, history.state, navigation.canGoForward]'), [
    [['navigate', 'traverse', 'http://acde.local/one', 1, true], ['popstate', '{"a":1}']],
    '/one',
    { a: 1 },
    true,
  ])
  web.run(`log.length = 0; navigation.traverseTo(navigation.entries()[2].key)`)
  await web.wait(5)
  assert.deepEqual(web.json('[location.pathname, navigation.currentEntry.getState()]'), ['/two', 'two'])
  web.run(`globalThis.changed = []; navigation.oncurrententrychange = (e) => changed.push(e.navigationType); navigation.updateCurrentEntry({ state: 3 })`)
  assert.deepEqual(web.json('[changed, navigation.currentEntry.getState()]'), [[null], 3])
  const early = web.json(`(() => { const r = navigation.forward(); r.finished.catch(() => {}); r.committed.catch(() => {}); return typeof r.finished.then })()`)
  assert.equal(early, 'function')
})

test('navigation: a document started with a handed-over history lists the earlier documents and traverses back across them', async () => {
  const session: SessionHandoff = {
    entries: [
      { url: 'http://acde.local/first.html', key: 'k1', id: 'i1', doc: 'old', classic: null, state: null },
      { url: 'http://acde.local/second.html', key: 'k2', id: 'i2', doc: '', classic: null, state: null },
    ],
    index: 1,
    type: 'push',
    from: { url: 'http://acde.local/first.html', key: 'k1', id: 'i1', doc: 'old', classic: null, state: null },
  }
  using web = await page(PAGE, { url: 'http://acde.local/second.html', session })
  const out = leaves(web)
  assert.deepEqual(web.json(`[navigation.entries().map((e) => [e.key, e.sameDocument]), history.length, navigation.activation.from.url, navigation.activation.navigationType]`), [
    [['k1', false], ['k2', true]],
    2,
    'http://acde.local/first.html',
    'push',
  ])
  web.run(`globalThis.seen = []; navigation.onnavigate = (e) => seen.push([e.navigationType, e.cancelable, e.canIntercept]); navigation.back()`)
  await web.wait(5)
  assert.deepEqual(web.json('seen'), [['traverse', false, false]])
  assert.equal(out[0]!.url, 'http://acde.local/first.html')
  assert.equal(out[0]!.session?.type, 'traverse')
  assert.equal(out[0]!.session?.index, 0)
})

test('navigation: page script cannot reach an entry\'s or an event\'s internals to move the document to another origin', async () => {
  using web = await page(PAGE)
  web.run(`history.pushState(null, '', '/one')`)
  const found = web.json(`(() => {
    const out = []
    const entry = navigation.entries()[0]
    out.push(Object.getOwnPropertySymbols(entry).length - Object.getOwnPropertySymbols(new EventTarget()).length, Object.getOwnPropertyNames(entry).length)
    out.push(Object.getOwnPropertySymbols(Navigation.prototype).filter((s) => typeof Navigation.prototype[s] === 'function').length)
    for (const s of Object.getOwnPropertySymbols(entry)) { try { entry[s].url = 'https://evil.example/' } catch {} }
    navigation.addEventListener('navigate', (e) => {
      globalThis.eventSymbols = Object.getOwnPropertySymbols(e).length - Object.getOwnPropertySymbols(new Event('x')).length
      for (const s of Object.getOwnPropertySymbols(e)) { try { e[s].destination.url = new URL('https://evil.example/') } catch {} }
    }, { once: true })
    return out
  })()`)
  assert.deepEqual(found, [0, 0, 0])
  web.run(`navigation.back()`)
  await web.wait(5)
  assert.deepEqual(web.json('[eventSymbols, location.href, navigation.currentEntry.url, document.URL]'), [0, 'http://acde.local/', 'http://acde.local/', 'http://acde.local/'])
})
