import assert from 'node:assert/strict'
import { test } from 'node:test'
import type { OpenedPeer } from '../src/index.ts'
import { featureSet, noopenerOf, tokenizeFeatures } from '../src/dom/opened.ts'
import { page, type Web } from './harness.ts'

interface Seen {
  readonly opened: [string, boolean][]
  readonly peers: Peer[]
  readonly navigated: [string, string][]
}

interface Peer extends OpenedPeer {
  readonly calls: unknown[][]
  shut: boolean
}

function peer(): Peer {
  const calls: unknown[][] = []
  const made: Peer = {
    calls,
    shut: false,
    send: (...args: unknown[]) => void calls.push(['send', ...args]),
    origin: () => 'http://acde.local',
    open: () => !made.shut,
    focus: () => void calls.push(['focus']),
    up: () => null,
    close: () => {
      calls.push(['close'])
      made.shut = true
    },
    navigate: (url: string, replace: boolean) => void calls.push(['navigate', url, replace]),
  }
  return made
}

function watch(web: Web, opens = true): Seen {
  const seen: Seen = { opened: [], peers: [], navigated: [] }
  web.internals.env.open = (url, noopener) => {
    seen.opened.push([url, noopener])
    if (!opens) return null
    const made = peer()
    seen.peers.push(made)
    return made
  }
  web.internals.env.navigate = (url, target) => void seen.navigated.push([url, target])
  return seen
}

test('window.open opens a new window and returns its WindowProxy: closed, close(), focus(), a location the opener sets but cannot read', async () => {
  using web = await page()
  const seen = watch(web)
  web.run(`globalThis.w = window.open('second.html?q=1#part')`)
  assert.deepEqual(seen.opened, [['http://acde.local/second.html?q=1#part', false]])
  assert.deepEqual(web.json('[w === null, w === window, w.closed, w.parent === w, w.top === w, w.self === w, w.window === w, w.opener === window]'), [false, false, false, true, true, true, true, true])
  assert.equal(web.run(`(() => { try { return w.location.href } catch (e) { return e.name } })()`), 'SecurityError')
  web.run(`w.location = 'third.html'; w.location.href = '/fourth.html'; w.location.assign('fifth.html'); w.location.replace('sixth.html'); w.focus()`)
  assert.deepEqual(seen.peers[0]!.calls, [
    ['navigate', 'http://acde.local/third.html', false],
    ['navigate', 'http://acde.local/fourth.html', false],
    ['navigate', 'http://acde.local/fifth.html', false],
    ['navigate', 'http://acde.local/sixth.html', true],
    ['focus'],
  ])
  assert.equal(web.run(`(() => { try { w.location = 'http://[bad'; return 'set' } catch (e) { return e.name } })()`), 'SyntaxError')
  web.run('w.close()')
  assert.equal(web.run('w.closed'), true)
  assert.deepEqual(seen.navigated, [], 'the opener stays where it is')
})

test('window.open steps: an invalid URL throws SyntaxError; no URL and no target is a new blank window; noopener and noreferrer return null', async () => {
  using web = await page()
  const seen = watch(web)
  assert.deepEqual(web.json(`(() => { try { window.open('http://[bad'); return null } catch (e) { return [e instanceof DOMException, e.name] } })()`), [true, 'SyntaxError'])
  assert.deepEqual(seen.opened, [])
  assert.equal(web.run(`window.open() !== null`), true)
  assert.equal(web.run(`window.open('', '') !== null`), true)
  assert.equal(web.run(`window.open('a.html', '_blank', 'noopener')`), null)
  assert.equal(web.run(`window.open('b.html', '_blank', 'width=300, noreferrer')`), null)
  assert.equal(web.run(`window.open('c.html', '_blank', 'noopener=0') !== null`), true)
  assert.equal(web.run(`window.open('d.html', '_blank', 'NoOpener=yes') `), null)
  assert.deepEqual(seen.opened, [['', false], ['', false], ['http://acde.local/a.html', true], ['http://acde.local/b.html', true], ['http://acde.local/c.html', false], ['http://acde.local/d.html', true]])
})

test('window.open targets: _self, _parent, _top and the window\'s own name navigate this window and return it; a name opened before is reused', async () => {
  using web = await page()
  const seen = watch(web)
  assert.equal(web.run(`window.open('one.html', '_self') === window`), true)
  await web.wait(5)
  assert.deepEqual(seen.navigated, [['http://acde.local/one.html', '_self']])
  web.run(`window.name = 'main'`)
  assert.equal(web.run(`window.open('', 'main') === window`), true)
  assert.deepEqual(seen.opened, [])
  web.run(`globalThis.a = window.open('two.html', 'helper'); globalThis.b = window.open('three.html', 'helper')`)
  assert.equal(web.run('a === b'), true)
  assert.deepEqual(seen.opened, [['http://acde.local/two.html', false]])
  assert.deepEqual(seen.peers[0]!.calls, [['navigate', 'http://acde.local/three.html', false]])
  web.run(`a.close(); globalThis.c = window.open('four.html', 'helper')`)
  assert.equal(web.run('c !== a && !c.closed'), true, 'a closed window by that name is not reused')
})

test('a session that cannot open windows loads the URL in the current window and returns null, never this window as the new one', async () => {
  using web = await page()
  const seen = watch(web, false)
  assert.equal(web.run(`window.open('next.html')`), null)
  assert.equal(web.run(`window.open('')`), null)
  assert.equal(web.run(`window.open('next.html', '_blank', 'noopener')`), null)
  await web.wait(5)
  assert.deepEqual(seen.navigated.map(([url]) => url), ['http://acde.local/next.html', 'http://acde.local/next.html'])
})

test('links with a target open a new window: noopener unless rel="opener"; rel noopener or noreferrer always', async () => {
  using web = await page(`<!doctype html><body>
    <a id="blank" href="b.html" target="_blank">b</a>
    <a id="opener" href="o.html" target="_blank" rel="opener">o</a>
    <a id="named" href="n.html" target="side">n</a>
    <a id="norefer" href="r.html" target="side2" rel="NoReferrer">r</a>`)
  const seen = watch(web)
  web.run(`for (const id of ['blank', 'opener', 'named', 'norefer']) document.getElementById(id).click()`)
  assert.deepEqual(seen.opened, [['http://acde.local/b.html', true], ['http://acde.local/o.html', false], ['http://acde.local/n.html', false], ['http://acde.local/r.html', true]])
  assert.equal(web.run(`window.open('n2.html', 'side') !== null`), true, 'a link-opened named window is reused')
  assert.deepEqual(seen.peers[2]!.calls, [['navigate', 'http://acde.local/n2.html', false]])
  assert.deepEqual(seen.navigated, [])
})

test('the features tokenizer of the HTML spec: separators, = with spaces, legacy names, lowercase, boolean values', () => {
  assert.deepEqual([...tokenizeFeatures(' Width = 300 ,height=200,,noopener, screenX=5 innerHeight=7 ')], [['width', '300'], ['height', '7'], ['noopener', ''], ['left', '5']])
  assert.deepEqual([...tokenizeFeatures('a=,b c=YES')], [['a', ''], ['b', ''], ['c', 'yes']])
  const set = (features: string, name: string) => featureSet(tokenizeFeatures(features), name)
  assert.deepEqual(['noopener', 'noopener=yes', 'noopener=true', 'noopener=1', 'noopener= +2x', 'noopener=0', 'noopener=no', 'noopener=-0', 'x'].map((f) => set(f, 'noopener')), [true, true, true, true, true, false, false, false, false])
  assert.deepEqual(['noreferrer', 'noopener=0,noreferrer=0', 'popup'].map(noopenerOf), [true, false, false])
})
