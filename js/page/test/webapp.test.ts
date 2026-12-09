import assert from 'node:assert/strict'
import { test } from 'node:test'
import { bindHost } from '../../dom/src/core/host.ts'
import { createWeb } from '../../dom/test/harness.ts'
import { MockHost } from '../../dom/test/mock/host.ts'
import { bindNatives } from '../src/sys/natives.ts'
import { WebAppPage, WindowTitle } from '../src/webapp.ts'

bindHost({}, new MockHost())
bindNatives({ host: { logEnabled: () => false, log: () => {} } } as never)

type Ask = (kind: string, message: string, value: string | null) => unknown

function page(dialogs: { token(): number; wait(token: number): string | null } | null = null) {
  const calls: [string, string, unknown[]][] = []
  const window = new EventTarget() as EventTarget & { Event: typeof Event }
  window.Event = Event
  const internals = { env: {} as Record<string, unknown>, window, document: {} }
  const rpc = { call: async (service: string, method: string, args: unknown[]) => void calls.push([service, method, args]) }
  new WebAppPage(internals as never, rpc as never, 'notes#1', dialogs)
  type Env = { navigate(url: string, target: string): void; reload(): void; close(): void; url: string; dialog: Ask | null }
  return { env: internals.env as Env, calls }
}

const nextTask = () => new Promise((done) => setTimeout(done, 5))

test('a navigation reaches the launcher after the task that asked for it, not inside it', async () => {
  const { env, calls } = page()
  env.navigate('http://acde.local/next.html', '_self')
  assert.deepEqual(calls, [], 'nothing is sent while the task runs: its other replies go out first')
  await nextTask()
  assert.deepEqual(calls, [['window', 'reload', ['http://acde.local/next.html', null, { navigation: true }]]], 'marked a navigation: the backend stays')
})

test('reload and close wait for the task to end too', async () => {
  const { env, calls } = page()
  env.url = 'http://acde.local/'
  env.reload()
  assert.deepEqual(calls, [])
  await nextTask()
  assert.deepEqual(calls, [['window', 'reload', ['http://acde.local/', null]]], 'a reload has no navigation mark')
  const other = page()
  other.env.close()
  assert.deepEqual(other.calls, [])
  await nextTask()
  assert.deepEqual(other.calls, [['window', 'close', []]])
})

test('the desktop page reloads through the launcher too, once, and stays when beforeunload says so', async () => {
  const calls: [string, string, unknown[]][] = []
  const window = new EventTarget() as EventTarget & { Event: typeof Event }
  window.Event = Event
  const env = { url: 'http://acde.local/' } as { url: string; reload(): void }
  const rpc = { call: async (service: string, method: string, args: unknown[]) => void calls.push([service, method, args]) }
  WebAppPage.reloadable({ env, window, document: {} } as never, rpc as never, 'desktop', () => {})
  const stay = (event: Event) => event.preventDefault()
  window.addEventListener('beforeunload', stay)
  env.reload()
  await nextTask()
  assert.deepEqual(calls, [], 'a page that cancels beforeunload stays')
  window.removeEventListener('beforeunload', stay)
  env.reload()
  env.reload()
  await nextTask()
  assert.deepEqual(calls, [['window', 'reload', ['http://acde.local/', null]]])
})

test('F5 and Ctrl+R reload the desktop page unless the page took the key', async () => {
  const calls: [string, string, unknown[]][] = []
  const window = new EventTarget() as EventTarget & { Event: typeof Event }
  window.Event = Event
  const env = { url: 'http://acde.local/' } as { url: string; reload(): void }
  const rpc = { call: async (service: string, method: string, args: unknown[]) => void calls.push([service, method, args]) }
  WebAppPage.reloadable({ env, window, document: {} } as never, rpc as never, 'desktop', () => {})
  const plain = { ctrlKey: false, altKey: false, metaKey: false, repeat: false }
  const key = (init: Record<string, unknown>) => Object.assign(new Event('keydown', { cancelable: true }), { ...plain, ...init })
  const taken = key({ key: 'F5' })
  taken.preventDefault()
  window.dispatchEvent(taken)
  window.dispatchEvent(key({ key: 'r' }))
  await nextTask()
  assert.deepEqual(calls, [], 'a key the page prevented, and a plain r, do nothing')
  window.dispatchEvent(key({ key: 'R', ctrlKey: true }))
  await nextTask()
  assert.deepEqual(calls, [['window', 'reload', ['http://acde.local/', null]]])
})

test('a page that redefines NodeList length still has its title followed', async () => {
  using web = createWeb()
  web.run(`document.head.innerHTML = '<title>first</title>'
    Object.defineProperty(NodeList.prototype, 'length', { get() { return 10 } })`)
  const calls: [string, string, unknown[]][] = []
  const rpc = { call: async (service: string, method: string, args: unknown[]) => void calls.push([service, method, args]) }
  const app = new WebAppPage(web.internals as never, rpc as never, 'wpt#1')
  app.loaded(false)
  web.run(`document.querySelector('title').firstChild.data = 'second'`)
  web.endTask()
  await nextTask()
  assert.deepEqual(calls.filter(([, method]) => method === 'setTitle').map(([, , args]) => args), [['second']])
})

test('the window title follows the page, and the manifest name only stands in until the page names itself', () => {
  const shown: string[] = []
  const title = new WindowTitle((text) => void shown.push(text), '设置')
  title.show('')
  title.show('Settings')
  title.show('')
  title.show('Settings')
  title.show('Text Editor')
  assert.deepEqual(shown, ['设置', 'Settings', 'Text Editor'], 'an empty title later keeps the last one, a repeat is not sent')
})

test('a dialog sends its request with a token and blocks on that token until the answer, which it reads as JSON', () => {
  const waited: number[] = []
  const answers = new Map([[9, '{"accept":true,"text":"Ada"}'], [10, 'null'], [11, '{"accept":"yes"}']])
  let next = 9
  const wait = (token: number) => {
    waited.push(token)
    return answers.get(token) ?? null
  }
  const { env, calls } = page({ token: () => next++, wait })
  const ask = env.dialog!
  assert.deepEqual(ask('prompt', 'Name?', 'x'), { accept: true, text: 'Ada' })
  assert.equal(ask('confirm', 'Go?', null), null, 'no desktop')
  assert.equal(ask('confirm', 'Go?', null), null, 'a malformed answer is no answer')
  assert.deepEqual(waited, [9, 10, 11])
  assert.deepEqual(calls[0], ['window', 'dialog', [{ kind: 'prompt', message: 'Name?', value: 'x', token: 9 }]])
  assert.deepEqual(calls[1], ['window', 'dialog', [{ kind: 'confirm', message: 'Go?', token: 10 }]])
  assert.equal(page().env.dialog, null, 'without the natives (a frame, a desktop) the page keeps its own dialogs')
})

test('acde.window.alias takes a <scheme>:// prefix and a path of the page\'s origin', async () => {
  const { WindowSelf } = await import('../src/remote.ts')
  const added: [string, string][] = []
  const surface = new Proxy({}, { get: () => () => undefined })
  const self = new WindowSelf({} as never, surface as never, globalThis as never, null, WindowSelf.output(0, 0, 1), (from, to) => void added.push([from, to]))
  self.api.alias('vscode-file://', '/__acde_electron/protocol/vscode-file/~')
  assert.deepEqual(added, [['vscode-file://', '/__acde_electron/protocol/vscode-file/~']])
  assert.throws(() => self.api.alias('no-scheme', '/x'), /from is a URL prefix/)
  assert.throws(() => self.api.alias('app://', 'https://example.com/'), /to is a path/)
  assert.throws(() => self.api.alias('app://', '//example.com/'), /to is a path/)
})

test('acde.window.load and reload hand the navigation to the page as the user agent\'s', async () => {
  const { WindowSelf } = await import('../src/remote.ts')
  const surface = new Proxy({}, { get: () => () => undefined })
  const self = new WindowSelf({} as never, surface as never, globalThis as never, null, WindowSelf.output(0, 0, 1))
  assert.throws(() => self.api.load('/x'), /cannot navigate/, 'a page without a navigator says so')
  const loads: [string | null, string][] = []
  self.onLoad = (url, history) => void loads.push([url, history])
  self.api.load('/index.html')
  self.api.load('app://obsidian.md/index.html', { history: 'replace' })
  self.api.reload()
  assert.deepEqual(loads, [['/index.html', 'push'], ['app://obsidian.md/index.html', 'replace'], [null, 'replace']])
  assert.throws(() => self.api.load(1 as never), /url is a string/)
  assert.throws(() => self.api.load('/x', { history: 'auto' as never }), /history is 'push' or 'replace'/)
})

test('acde.window.serveScheme takes a scheme name and hands it to the page', async () => {
  const { WindowSelf } = await import('../src/remote.ts')
  const surface = new Proxy({}, { get: () => () => undefined })
  const self = new WindowSelf({} as never, surface as never, globalThis as never, null, WindowSelf.output(0, 0, 1))
  const served: [string, boolean][] = []
  self.onServeScheme = (name, standard) => void served.push([name, standard])
  self.api.serveScheme('app', { standard: true })
  self.api.serveScheme('vscode-file')
  assert.deepEqual(served, [['app', true], ['vscode-file', false]])
  assert.throws(() => self.api.serveScheme('app://'), /a URL scheme, without the colon/)
  assert.throws(() => self.api.serveScheme('1x'), /a URL scheme/)
})

function opening(opens: true | 'needs-multiple' | 'not-here', answer: (url: string) => unknown = () => ({ window: 7 })) {
  const web = createWeb()
  const calls: [string, string, unknown[]][] = []
  const rpc = {
    call: async (service: string, method: string, args: unknown[]) => {
      calls.push([service, method, args])
      if (`${service}.${method}` !== 'window.open') return null
      const given = answer(String(args[0]))
      if (given instanceof Error) throw given
      return given
    },
  }
  const app = new WebAppPage(web.internals as never, rpc as never, 'notes#1', null, opens)
  return { web, app, calls, ofOpened: () => calls.filter(([, method]) => method === 'open' || method === 'opened' || method === 'openUrl').map(([, method, args]) => [method, ...args]) }
}

test('window.open of a page of the app opens a window through the session; the handle closes, focuses and navigates it by its window id', async () => {
  const { web, app, ofOpened } = opening(true)
  using _ = web
  web.run(`globalThis.w = window.open('second.html#a'); w.location = 'third.html'; w.focus()`)
  assert.equal(web.run('w.closed'), false)
  await nextTask()
  web.run(`w.location.replace('/fourth.html'); w.close()`)
  await nextTask()
  assert.deepEqual(ofOpened(), [
    ['open', 'http://acde.local/second.html#a'],
    ['opened', 7, 'navigate', 'http://acde.local/third.html', false],
    ['opened', 7, 'focus'],
    ['opened', 7, 'navigate', 'http://acde.local/fourth.html', true],
    ['opened', 7, 'close'],
  ], 'calls made before the window exists wait for it, in order')
  assert.equal(web.run('w.closed'), true)
  web.run(`globalThis.v = window.open('second.html')`)
  await nextTask()
  app.openedClosed(7)
  assert.equal(web.run('v.closed'), true, 'the user closing the window reaches the handle')
})

test('window.open(\'\') opens nothing until the opener sets a location; external URLs go to the system and give a closed handle', async () => {
  const { web, ofOpened } = opening(true)
  using _ = web
  web.run(`globalThis.blank = window.open(''); globalThis.ext = window.open('https://example.com/a')`)
  await nextTask()
  assert.deepEqual(web.json('[blank.closed, ext === null, ext.closed]'), [false, false, true])
  assert.deepEqual(ofOpened(), [['openUrl', 'https://example.com/a']])
  web.run(`blank.location.href = 'report.html'`)
  await nextTask()
  assert.deepEqual(ofOpened().at(-1), ['open', 'http://acde.local/report.html'])
  web.run(`globalThis.never = window.open(''); never.close(); never.location = 'x.html'`)
  await nextTask()
  assert.equal(ofOpened().length, 2, 'a blank window closed before it got a URL opens nothing')
})

test('a refused window.open gives a closed handle; without new windows the page loads here and window.open returns null', async () => {
  const refused = opening(true, () => Object.assign(new Error('not multiple'), { status: 409 }))
  using _ = refused.web
  refused.web.run(`globalThis.w = window.open('second.html')`)
  await nextTask()
  assert.equal(refused.web.run('w.closed'), true)
  const alone = opening('needs-multiple')
  using __ = alone.web
  const warned: unknown[][] = []
  const warn = console.warn
  console.warn = (...args: unknown[]) => void warned.push(args)
  try {
    assert.equal(alone.web.run(`window.open('second.html')`), null)
    await nextTask()
  } finally {
    console.warn = warn
  }
  assert.deepEqual(alone.ofOpened(), [])
  assert.deepEqual(alone.calls.map(([, method, args]) => [method, args[0]]), [['reload', 'http://acde.local/second.html']])
  assert.equal(warned.length, 1, 'the fallback is told once on the console')
  assert.match(String(warned[0]![0]), /"multiple": true/)
})

test('without new windows the console hint names the reason once: the manifest for a single-window app, the session otherwise', async () => {
  const warned: unknown[][] = []
  const warn = console.warn
  console.warn = (...args: unknown[]) => void warned.push(args)
  try {
    const session = opening('not-here')
    using _ = session.web
    session.web.run(`window.open(''); window.open('')`)
    await nextTask()
  } finally {
    console.warn = warn
  }
  assert.equal(warned.length, 1)
  assert.match(String(warned[0]![0]), /session opens no new windows/)
  assert.doesNotMatch(String(warned[0]![0]), /multiple/)
})
