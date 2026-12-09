import assert from 'node:assert/strict'
import { test } from 'node:test'
import { SEVERED, type FrameSource, type IframesNative } from '../src/index.ts'
import { page, type Web } from './harness.ts'

function frames(): { native: IframesNative; opened: [string, string | null][]; closed: number[] } {
  const opened: [string, string | null][] = []
  const closed: number[] = []
  let next = 1
  const native: IframesNative = {
    open: (_element: number, source: FrameSource) => {
      opened.push([source.url, source.srcdoc])
      return next++
    },
    close: (frame: number) => {
      closed.push(frame)
    },
    input: () => {},
    post: () => {},
    onEvent: () => {},
    postParent: () => {},
    onParent: () => {},
    document: async () => ({ url: '', resources: [] }),
  }
  return { native, opened, closed }
}

function leaves(web: Web): [string, string][] {
  const left: [string, string][] = []
  web.internals.env.navigate = (url: string, target: string) => {
    left.push([url, target])
  }
  web.internals.env.open = (url: string) => {
    left.push([url, 'new window'])
    return SEVERED
  }
  return left
}

const FORMS = `<!doctype html><html><body>
  <iframe name="sink"></iframe>
  <form id="get" action="/doc" target="sink"><input name="from" value="form"></form>
  <form id="post" action="/doc" method="post" target="sink"><input name="from" value="post"></form>
  <form id="other" action="/doc" target="Sink"><input name="from" value="other"></form>
</body></html>`

test('a GET form whose target names an iframe in this document navigates that iframe and leaves the window, as in Chrome', async () => {
  const { native, opened, closed } = frames()
  using web = await page(FORMS, { iframes: native })
  const left = leaves(web)
  assert.deepEqual(opened, [['http://acde.local/', '']])
  web.run(`document.getElementById('get').submit()`)
  await web.wait(5)
  assert.deepEqual(opened.slice(1), [['http://acde.local/doc?from=form', null]])
  assert.deepEqual(closed, [1])
  assert.deepEqual(left, [])
})

test('a form target that matches no iframe name exactly goes to env.navigate, and a POST to a named iframe is not sent', async () => {
  const { native, opened } = frames()
  using web = await page(FORMS, { iframes: native })
  const left = leaves(web)
  web.run(`document.getElementById('other').submit()`)
  await web.wait(5)
  web.run(`document.getElementById('post').submit()`)
  await web.wait(5)
  assert.equal(opened.length, 1)
  assert.deepEqual(left, [['http://acde.local/doc?from=other', 'Sink']])
  assert.ok(web.host.logs.some(([, text]) => text.includes('is a frame or another window')))
})

const LINKS = `<!doctype html><html><body>
  <iframe name="sink"></iframe>
  <a id="in-frame" href="/doc?from=link" target="sink">frame</a>
  <a id="other" href="/doc?from=other" target="Sink">other</a>
</body></html>`

test('a link whose target names an iframe in this document navigates that iframe and leaves the window, as in Chrome', async () => {
  const { native, opened, closed } = frames()
  using web = await page(LINKS, { iframes: native })
  const left = leaves(web)
  web.run(`document.getElementById('in-frame').click()`)
  web.run(`document.getElementById('other').click()`)
  await web.wait(5)
  assert.deepEqual(opened, [['http://acde.local/', ''], ['http://acde.local/doc?from=link', null]])
  assert.deepEqual(closed, [1])
  assert.deepEqual(left, [['http://acde.local/doc?from=other', 'new window']])
})
