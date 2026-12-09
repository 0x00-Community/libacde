import assert from 'node:assert/strict'
import { test } from 'node:test'
import { SEVERED, type FrameSource, type IframesNative } from '../src/index.ts'
import { page, type Web } from './harness.ts'

type Left = [url: string, target: string]

function leaves(web: Web): Left[] {
  const left: Left[] = []
  web.internals.env.navigate = (url: string, target: string) => {
    left.push([url, target])
  }
  web.internals.env.open = (url: string) => {
    left.push([url, 'new window'])
    return SEVERED
  }
  return left
}

function logged(web: Web, text: string): boolean {
  return web.host.logs.some(([, line]) => line.includes(text))
}

const FORMS = `<!doctype html><html><body>
  <form id="self" action="/self"><input name="a" value="1"></form>
  <form id="top" action="/top" target="_top"></form>
  <form id="parent" action="/parent" target="_parent"></form>
  <form id="blank" action="/blank" target="_blank"></form>
  <a id="link-top" href="/link-top" target="_top">top</a>
  <a id="link-blank" href="/link-blank" target="_blank">blank</a>
</body></html>`

function framed(sandbox: readonly string[] | null, parentIsFrame = false) {
  return page(FORMS, { parentOrigin: 'http://acde.local', sandbox, parentIsFrame })
}

test('a document sandboxed without allow-forms submits nothing: no submit event, no navigation, as in Chrome', async () => {
  using web = await framed(['allow-scripts'])
  const left = leaves(web)
  web.run(`globalThis.log = []
    const f = document.getElementById('self')
    f.addEventListener('submit', () => log.push('submit'))
    f.submit()
    f.requestSubmit()`)
  await web.wait(5)
  assert.deepEqual(web.json('log'), [])
  assert.deepEqual(left, [])
  assert.ok(logged(web, "sandboxed without 'allow-forms'"))
})

test('a document sandboxed with allow-forms submits, and a document that is not sandboxed does too', async () => {
  for (const sandbox of [['allow-scripts', 'allow-forms'], null]) {
    using web = await framed(sandbox)
    const left = leaves(web)
    web.run(`document.getElementById('self').submit()`)
    await web.wait(5)
    assert.deepEqual(left, [['http://acde.local/self?a=1', '_self']], String(sandbox))
  }
})

test('_top from a sandboxed frame needs allow-top-navigation, or allow-top-navigation-by-user-activation and an activation', async () => {
  {
    using web = await framed(['allow-scripts', 'allow-forms'])
    const left = leaves(web)
    web.run(`document.getElementById('top').submit(); document.getElementById('link-top').click()`)
    await web.wait(5)
    assert.deepEqual(left, [])
    assert.ok(logged(web, "without 'allow-top-navigation'"))
  }
  {
    using web = await framed(['allow-scripts', 'allow-forms', 'allow-top-navigation'])
    const left = leaves(web)
    web.run(`document.getElementById('top').submit(); document.getElementById('link-top').click()`)
    await web.wait(5)
    assert.deepEqual(left, [['http://acde.local/link-top', '_top'], ['http://acde.local/top', '_top']])
  }
  {
    using web = await framed(['allow-scripts', 'allow-forms', 'allow-top-navigation-by-user-activation'])
    const left = leaves(web)
    web.run(`document.getElementById('link-top').click()`)
    assert.deepEqual(left, [])
    web.internals.input.key('keydown', 'a', 'KeyA')
    web.run(`document.getElementById('link-top').click()`)
    assert.deepEqual(left, [['http://acde.local/link-top', '_top']])
  }
})

test('_parent from a sandboxed frame: the top-navigation rule when the parent is the top window, refused when the parent is a frame', async () => {
  {
    using web = await framed(['allow-scripts', 'allow-forms'])
    const left = leaves(web)
    web.run(`document.getElementById('parent').submit()`)
    await web.wait(5)
    assert.deepEqual(left, [])
  }
  {
    using web = await framed(['allow-scripts', 'allow-forms', 'allow-top-navigation'])
    const left = leaves(web)
    web.run(`document.getElementById('parent').submit()`)
    await web.wait(5)
    assert.deepEqual(left, [['http://acde.local/parent', '_parent']])
  }
  {
    using web = await framed(['allow-scripts', 'allow-forms', 'allow-top-navigation'], true)
    const left = leaves(web)
    web.run(`document.getElementById('parent').submit()`)
    await web.wait(5)
    assert.deepEqual(left, [])
    assert.ok(logged(web, 'may navigate only itself, its own frames and the top window'))
  }
  {
    using web = await framed(null, true)
    const left = leaves(web)
    web.run(`document.getElementById('parent').submit()`)
    await web.wait(5)
    assert.deepEqual(left, [['http://acde.local/parent', '_parent']])
  }
})

test('_top and _parent in a document that is not in a frame are the document itself', async () => {
  using web = await page(FORMS, { sandbox: null })
  const left = leaves(web)
  web.run(`document.getElementById('top').submit()`)
  await web.wait(5)
  assert.deepEqual(left, [['http://acde.local/top', '_self']])
})

test('_blank from a sandboxed frame needs allow-popups', async () => {
  {
    using web = await framed(['allow-scripts', 'allow-forms'])
    const left = leaves(web)
    web.run(`document.getElementById('blank').submit(); document.getElementById('link-blank').click()`)
    await web.wait(5)
    assert.deepEqual(left, [])
    assert.ok(logged(web, "without 'allow-popups'"))
  }
  {
    using web = await framed(['allow-scripts', 'allow-forms', 'allow-popups'])
    const left = leaves(web)
    web.run(`document.getElementById('blank').submit(); document.getElementById('link-blank').click()`)
    await web.wait(5)
    assert.deepEqual(left, [['http://acde.local/link-blank', 'new window'], ['http://acde.local/blank', '_blank']])
  }
})

function parentFrames(): { native: IframesNative; send: (frame: number, kind: string, url: string) => void; opened: FrameSource[] } {
  let listener: ((frame: number, kind: string, origin: string, data: Uint8Array | null) => void) | null = null
  const opened: FrameSource[] = []
  const native: IframesNative = {
    open: (_element: number, source: FrameSource) => {
      opened.push(source)
      return opened.length
    },
    close: () => {},
    input: () => {},
    post: () => {},
    onEvent: (given) => {
      listener = given
    },
    postParent: () => {},
    onParent: () => {},
  }
  return { native, opened, send: (frame, kind, url) => listener!(frame, kind, 'http://acde.local', new TextEncoder().encode(url)) }
}

test('the parent checks the frame element\'s sandbox again before a frame navigates it, and tells a frame whether it is nested', async () => {
  const { native, send, opened } = parentFrames()
  using web = await page(`<!doctype html><html><body><iframe sandbox="allow-scripts"></iframe><iframe sandbox="allow-scripts allow-top-navigation"></iframe></body></html>`, { iframes: native })
  const left = leaves(web)
  assert.deepEqual(JSON.parse(JSON.stringify(opened.map((s) => [s.sandbox, s.inFrame]))), [[['allow-scripts'], false], [['allow-scripts', 'allow-top-navigation'], false]])
  send(1, 'top', 'http://acde.local/one')
  send(1, 'parent', 'http://acde.local/two')
  await web.wait(5)
  assert.deepEqual(left, [])
  send(2, 'top', 'http://acde.local/three')
  await web.wait(5)
  assert.deepEqual(left, [['http://acde.local/three', '_self']])
})

const NESTED = `<!doctype html><html><body>
  <iframe sandbox="allow-scripts allow-top-navigation"></iframe>
  <iframe></iframe>
  <iframe sandbox="allow-scripts allow-top-navigation-by-user-activation"></iframe>
</body></html>`

test('a parent that is itself a frame refuses a sandboxed child that asks to navigate it or to open a window, whatever the child checked', async () => {
  const { native, send } = parentFrames()
  using web = await page(NESTED, { iframes: native, parentOrigin: 'http://acde.local', parentIsFrame: true })
  const left = leaves(web)
  send(1, 'parent', 'http://acde.local/sandboxed')
  await web.wait(5)
  assert.deepEqual(left, [])
  assert.ok(logged(web, 'the parent is not the top window'))
  send(1, 'open', 'http://acde.local/popup')
  await web.wait(5)
  assert.deepEqual(left, [])
  send(2, 'parent', 'http://acde.local/plain')
  send(1, 'top', 'http://acde.local/top')
  send(2, 'open', 'http://acde.local/window')
  await web.wait(5)
  assert.deepEqual(left, [['http://acde.local/plain', '_self'], ['http://acde.local/top', '_top'], ['http://acde.local/window', 'new window']])
})

test('allow-top-navigation-by-user-activation counts only input the parent passed to that frame in the last five seconds', async () => {
  const { native, send } = parentFrames()
  using web = await page(NESTED, { iframes: native })
  const left = leaves(web)
  send(3, 'top', 'http://acde.local/no-input')
  web.internals.input.key('keydown', 'a', 'KeyA')
  send(3, 'top', 'http://acde.local/parent-input')
  web.run(`__acdeDom.frameActivated(1)`)
  send(3, 'top', 'http://acde.local/other-frame-input')
  await web.wait(5)
  assert.deepEqual(left, [])
  assert.ok(logged(web, 'with a user activation in the frame'))
  assert.equal(web.run(`__acdeDom.frameOf(document.querySelectorAll('iframe')[2])`), 3)
  web.run(`__acdeDom.frameActivated(3)`)
  send(3, 'top', 'http://acde.local/activated')
  await web.wait(5)
  assert.deepEqual(left, [['http://acde.local/activated', '_self']])
  const now = web.host.now.bind(web.host)
  web.host.now = () => now() + 5001
  send(3, 'top', 'http://acde.local/stale')
  await web.wait(5)
  assert.deepEqual(left, [['http://acde.local/activated', '_self']])
})

test('a frame inside a sandboxed frame keeps its parent\'s restrictions: its tokens are the ones both allow', async () => {
  const { native, opened } = parentFrames()
  using web = await page(`<!doctype html><html><body><iframe srcdoc="<p>a</p>"></iframe><iframe sandbox="allow-scripts allow-forms allow-popups" srcdoc="<p>b</p>"></iframe></body></html>`, {
    iframes: native, parentOrigin: 'http://acde.local', sandbox: ['allow-scripts', 'allow-popups'],
  })
  assert.deepEqual(JSON.parse(JSON.stringify(opened.map((s) => [s.sandbox, s.inFrame]))), [[['allow-scripts', 'allow-popups'], true], [['allow-scripts', 'allow-popups'], true]])
  web.close()
})
