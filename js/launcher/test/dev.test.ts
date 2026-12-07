import assert from 'node:assert/strict'
import { describe, test } from 'node:test'
import { DevChannel, type DevHost, type DevTarget } from '../src/dev/dev.ts'
import type { Inspect } from '../src/dev/inspect.ts'
import { bindNatives } from '../../page/src/sys/natives.ts'

bindNatives({ host: {}, sys: { platform: 'linux', argv: [], pid: 1, stderr: () => undefined } } as never)

function channel(evaluate: (code: string) => unknown = () => null, production = false, extra: Partial<DevHost['shell']> = {}, inspectApi?: Pick<Inspect['api'], 'snapshot' | 'query' | 'act' | 'run'>) {
  const answers: { id: number; ok: boolean; payload: unknown }[] = []
  const posted: Record<string, unknown>[] = []
  const calls: [string, string, readonly unknown[]][] = []
  const updates: [number, unknown][] = []
  const page: DevTarget = {
    name: 'notes#1', app: 'notes', kind: 'app', window: 1, title: 'Notes', frame: 32,
    call: async (service, method, args) => {
      calls.push([service, method, args])
      return service === 'debug' ? evaluate(String(args[0])) : { clock: method }
    },
    post: (message) => void posted.push(message),
  }
  let reloads = 0
  const host: DevHost = {
    shell: {
      devRespond: (id, ok, payload) => void answers.push({ id, ok, payload: ok ? JSON.parse(payload) : payload }),
      devUpdate: (id, json) => updates.push([id, JSON.parse(json)]) > 0,
      screenshot: async () => ({ width: 10, height: 20 }),
      ...extra,
    },
    page: () => page,
    inspect: () => {
      if (!inspectApi) throw new Error('no inspect in this test')
      return { api: inspectApi } as Inspect
    },
    reload: async () => void reloads++,
    production,
  }
  const dev = new DevChannel(host)
  const ask = async (request: Record<string, unknown>) => {
    await dev.request(JSON.stringify({ type: 'request', ...request }))
    return answers.at(-1)!
  }
  return { dev, answers, posted, calls, updates, ask, reloads: () => reloads }
}

describe('choose answers the next message box the runtime shows for a backend', () => {
  test('a button by its index, the checkbox, or null to cancel; nothing else, and only where the runtime shows them', async () => {
    const given: [number | null, boolean][] = []
    const { ask } = channel(() => null, false, { answerMessage: (button, checked) => void given.push([button, checked]) })
    assert.deepEqual(await ask({ id: 1, op: 'choose', button: 1, checked: true }), { id: 1, ok: true, payload: { button: 1, checked: true } })
    assert.deepEqual(await ask({ id: 2, op: 'choose', button: null }), { id: 2, ok: true, payload: { button: null, checked: false } })
    assert.match(String((await ask({ id: 3, op: 'choose', button: -1 })).payload), /button's index/)
    assert.match(String((await ask({ id: 4, op: 'choose', button: 1, open: ['/a'] })).payload), /exactly one/)
    assert.deepEqual(given, [[1, true], [null, false]])
    const bare = channel()
    assert.match(String((await bare.ask({ id: 5, op: 'choose', button: 0 })).payload), /no message boxes/)
  })
})

describe('the single-app dev channel', () => {
  test('webs lists the one page, eval answers through the page, console reads what it posted', async () => {
    const { dev, ask } = channel((code) => (code === 'document.title' ? 'Notes' : undefined))
    assert.equal(dev.take({ devlog: 'console', time: 1, level: 'log', text: 'notes ready' }), true)
    assert.equal(dev.take({ rpc: 'call' }), false)
    const webs = [{ name: 'notes#1', app: 'notes', kind: 'app', window: 1, title: 'Notes' }]
    assert.deepEqual(await ask({ id: 1, op: 'webs' }), { id: 1, ok: true, payload: { webs } })
    assert.deepEqual(await ask({ id: 2, op: 'eval', web: 'notes', code: 'document.title' }), { id: 2, ok: true, payload: { value: 'Notes' } })
    const read = (await ask({ id: 3, op: 'console' })).payload as { entries: { text: string; web: string; app: string }[] }
    assert.deepEqual(read.entries.map((e) => [e.text, e.web, e.app]), [['notes ready', 'notes#1', 'notes']])
  })

  test('action hands its own app\'s call to the page and answers with the page\'s result, not approved', async () => {
    const { dev, posted, updates, answers } = channel()
    dev.prepare('notes#1', 'notes', [{ name: 'export', description: 'Export', inputSchema: { type: 'object' } }])
    const asked = dev.request(JSON.stringify({ type: 'request', id: 4, op: 'action', app: 'notes', action: 'export', call: 'c1' }))
    assert.deepEqual(posted, [{ type: 'operate', id: 'op-1', name: 'export', args: {}, caller: { id: 'acdev', session: 'host', run: 'c1' } }])
    assert.equal(dev.actionEvent({ type: 'pending', id: 'op-1' }), null)
    dev.actionEvent({ type: 'result', id: 'op-1', result: { ok: true, output: 3 } })
    await asked
    assert.deepEqual(updates, [[4, { kind: 'pending' }]])
    assert.deepEqual(answers.at(-1), { id: 4, ok: true, payload: { ok: true, output: 3, approved: false } })
    await dev.request(JSON.stringify({ type: 'request', id: 5, op: 'action', app: 'other', action: 'export', call: 'c2' }))
    assert.equal((answers.at(-1)!.payload as { error: { code: string } }).error.code, 'no_action')
    await dev.request(JSON.stringify({ type: 'request', id: 6, op: 'action', app: 'notes', action: 'nope', call: 'c3' }))
    assert.deepEqual(answers.at(-1)!.payload, { error: { code: 'no_action', message: 'notes declares no action nope' }, approved: false })
  })

  test('a failed build of the app is an error entry of its page, and the build after it an info entry', async () => {
    const { dev, posted, ask } = channel()
    dev.built({ type: 'devbuild', key: 'notes', data: { error: 'src/App.tsx:7:18: Unexpected token' } }, 5)
    dev.built({ type: 'devbuild', key: 'notes' }, 9)
    const errors = (await ask({ id: 7, op: 'console', level: 'errors' })).payload as { entries: Record<string, unknown>[] }
    assert.deepEqual(errors.entries.map((e) => [e['kind'], e['level'], e['web'], e['app'], e['time']]), [['build', 'error', 'notes#1', 'notes', 5]])
    assert.match(String(errors.entries[0]!['text']), /^build failed, the window still runs the last good build: src\/App\.tsx:7:18: Unexpected token$/)
    const all = (await ask({ id: 8, op: 'console' })).payload as { entries: Record<string, unknown>[] }
    assert.deepEqual(all.entries.map((e) => [e['level'], e['text']]).at(-1), ['info', 'built again after a failed build'])
    assert.deepEqual(posted, [])
  })

  test('a build entry for an app that has no page here is kept under the app id', async () => {
    const { dev, ask } = channel()
    dev.built({ type: 'devbuild', key: 'other', data: { error: 'boom' } }, 1)
    dev.built({ type: 'devbuild', data: { error: 'desk' } }, 2)
    const read = (await ask({ id: 9, op: 'console' })).payload as { entries: Record<string, unknown>[] }
    assert.deepEqual(read.entries.map((e) => [e['web'], e['app']]), [['other', 'other'], ['desktop', null]])
  })

  test('an unknown web, an op that does not exist, open and a request that is not JSON', async () => {
    const { dev, answers, ask } = channel()
    assert.match(String((await ask({ id: 4, op: 'eval', web: 'other', code: '1' })).payload), /no web other \(webs: notes#1/)
    assert.match(String((await ask({ id: 5, op: 'fly' })).payload), /no op fly in a single-app session/)
    assert.match(String((await ask({ id: 6, op: 'open', name: 'files' })).payload), /single-app session .* has no other apps/)
    await dev.request('not json')
    assert.equal(answers.length, 3)
    assert.ok(answers.every((a) => !a.ok))
  })

  test('permissions has nothing pending, answer finds no prompt, revoke revokes nothing', async () => {
    const { ask } = channel()
    assert.deepEqual((await ask({ id: 7, op: 'permissions' })).payload, { pending: [], decisions: [] })
    assert.equal((await ask({ id: 8, op: 'answer', prompt: 1, allow: true })).ok, false)
    assert.deepEqual((await ask({ id: 9, op: 'revoke', app: 'notes', capability: 'camera' })).payload, { app: 'notes', capability: 'camera', revoked: false })
  })

  test('routes go to the page now and to the next page through prepare; a used one-shot route goes away', async () => {
    const { dev, posted, ask } = channel()
    const routed = (await ask({ id: 10, op: 'route', url: '/api/*', status: 200, body: 'x', times: 1 })).payload as { id: number }
    assert.equal(posted.at(-1)!['type'], 'devroutes')
    assert.equal((posted.at(-1)!['routes'] as unknown[]).length, 1)
    assert.equal(dev.prepare('notes#1', 'notes').devRoutes.length, 1)
    assert.equal(dev.take({ devroute: routed.id }), true)
    assert.equal(dev.prepare('notes#1', 'notes').devRoutes.length, 0)
    assert.deepEqual((await ask({ id: 11, op: 'unroute' })).payload, { removed: 0, left: 0 })
  })

  test('init scripts reach the next page, once means once; reload, dialog, clock and emulate reach the page', async () => {
    const { dev, posted, calls, ask, reloads } = channel()
    await ask({ id: 12, op: 'init', code: 'window.a = 1', once: true })
    await ask({ id: 13, op: 'init', code: 'window.b = 2', web: 'notes' })
    await ask({ id: 24, op: 'unroute' })
    assert.deepEqual(dev.prepare('notes#1', 'notes').devInit, ['window.a = 1', 'window.b = 2'])
    assert.deepEqual(dev.prepare('notes#1', 'notes').devInit, ['window.b = 2'])
    assert.deepEqual((await ask({ id: 14, op: 'reload', web: 'notes' })).payload, { web: 'notes#1' })
    assert.equal(reloads(), 1)
    assert.deepEqual((await ask({ id: 15, op: 'dialog', accept: false })).payload, { web: 'notes#1', accept: false })
    assert.deepEqual(posted.at(-1), { type: 'devdialog', accept: false })
    await ask({ id: 16, op: 'clock', action: 'runFor', ms: 50 })
    assert.deepEqual(calls.at(-1), ['dev', 'clock', [{ action: 'runFor', ms: 50 }]])
    assert.equal((await ask({ id: 17, op: 'clock', action: 'runFor' })).ok, false)
    assert.deepEqual((await ask({ id: 18, op: 'emulate', colorScheme: 'dark' })).payload, { colorScheme: 'dark', emulated: true })
    assert.deepEqual(posted.at(-1), { type: 'colorscheme', dark: true })
  })

  test('the system colour scheme reaches the page unless emulate holds one; emulate null goes back to it', async () => {
    const { dev, posted, ask } = channel()
    dev.follow(true)
    assert.deepEqual([dev.dark, posted.at(-1)], [true, { type: 'colorscheme', dark: true }])
    const sent = posted.length
    dev.follow(true)
    assert.equal(posted.length, sent)
    await ask({ id: 1, op: 'emulate', colorScheme: 'light' })
    dev.follow(false)
    dev.follow(true)
    assert.deepEqual([dev.dark, posted.length], [false, sent + 1])
    await ask({ id: 2, op: 'emulate', colorScheme: null })
    assert.deepEqual([dev.dark, posted.at(-1)], [true, { type: 'colorscheme', dark: true }])
  })

  test('screen wants an absolute path; resize and the host-window-only ops say when the window cannot', async () => {
    const { ask } = channel()
    assert.equal((await ask({ id: 19, op: 'screen', path: 'shot.png' })).ok, false)
    assert.deepEqual((await ask({ id: 20, op: 'screen', path: '/tmp/shot.png' })).payload, { width: 10, height: 20, path: '/tmp/shot.png' })
    assert.match(String((await ask({ id: 21, op: 'resize', width: 400, height: 300 })).payload), /only host windows/)
    assert.match(String((await ask({ id: 22, op: 'clipboard' })).payload), /host windows only/)
    assert.match(String((await ask({ id: 23, op: 'pointer', x: 1, y: 2 })).payload), /no injected input/)
  })
})

describe('the lock page in a session', () => {
  test('answers as lock, marked lock, and is not the desktop', async () => {
    const answers: { id: number; ok: boolean; payload: string }[] = []
    const page: DevTarget = {
      name: DevChannel.LOCK, app: null, kind: 'desktop', window: 0, title: 'Lock', frame: 0, lock: true,
      call: async () => 'locked', post: () => {},
    }
    const dev = new DevChannel({
      shell: { screenshot: async () => ({ width: 0, height: 0 }) },
      page: () => page,
      inspect: () => { throw new Error('no inspect') },
      reload: async () => {},
      respond: (id, ok, payload) => void answers.push({ id, ok, payload }),
    })
    await dev.request(JSON.stringify({ id: 1, op: 'webs' }))
    await dev.request(JSON.stringify({ id: 2, op: 'clock', web: 'desktop', action: 'state' }))
    await dev.request(JSON.stringify({ id: 3, op: 'clock', web: 'lock', action: 'state' }))
    assert.deepEqual(JSON.parse(answers[0]!.payload), { webs: [{ name: 'lock', app: null, kind: 'desktop', window: 0, title: 'Lock', lock: true }] })
    assert.equal(answers[1]!.ok, false)
    assert.match(answers[1]!.payload, /no web desktop/)
    assert.equal(answers[2]!.ok, true)
  })
})

describe('the login page in a greeter session', () => {
  test('answers as greeter, and also as the desktop it is in its session', async () => {
    const answers: { id: number; ok: boolean; payload: string }[] = []
    const page: DevTarget = {
      name: DevChannel.GREETER, app: null, kind: 'desktop', window: 0, title: 'Login', frame: 0,
      call: async () => 'shown', post: () => {},
    }
    const dev = new DevChannel({
      shell: { screenshot: async () => ({ width: 0, height: 0 }) },
      page: () => page,
      inspect: () => { throw new Error('no inspect') },
      reload: async () => {},
      respond: (id, ok, payload) => void answers.push({ id, ok, payload }),
    })
    await dev.request(JSON.stringify({ id: 1, op: 'webs' }))
    await dev.request(JSON.stringify({ id: 2, op: 'clock', web: 'greeter', action: 'state' }))
    await dev.request(JSON.stringify({ id: 3, op: 'clock', web: 'desktop', action: 'state' }))
    await dev.request(JSON.stringify({ id: 4, op: 'clock', web: 'lock', action: 'state' }))
    assert.deepEqual(JSON.parse(answers[0]!.payload), { webs: [{ name: 'greeter', app: null, kind: 'desktop', window: 0, title: 'Login' }] })
    assert.deepEqual(answers.slice(1).map((a) => a.ok), [true, true, false])
    assert.match(answers[3]!.payload, /no web lock \(webs: greeter;/)
  })
})

describe('a dev request still running when the launcher ends', () => {
  test('settle waits for it, but no longer than it is told', async () => {
    const answers: number[] = []
    const dev = new DevChannel({
      shell: { screenshot: async () => ({ width: 0, height: 0 }) },
      page: () => null,
      inspect: () => { throw new Error('no inspect') },
      reload: async () => {},
      respond: (id) => void answers.push(id),
    })
    await dev.settle(10)
    void dev.request(JSON.stringify({ id: 1, op: 'webs' }))
    await dev.settle(1000)
    assert.deepEqual(answers, [1])
  })
})

describe('a production session (no ACDE_DEV)', () => {
  test('answers webs, snapshot, query, act and run, and nothing else', async () => {
    const dispatched: unknown[][] = []
    const snapshot = { text: 'Notes', windows: [], trees: {} }
    const query = { window: 'w1', count: 0, nodes: [], windows: [] }
    const act = { ok: true, text: 'clicked' }
    const run = { ok: true, text: 'ran' }
    const { ask, calls } = channel(() => 'secret', true, {}, {
      snapshot: async (...args) => { dispatched.push(['snapshot', ...args]); return snapshot },
      query: async (...args) => { dispatched.push(['query', ...args]); return query },
      act: async (...args) => { dispatched.push(['act', ...args]); return act },
      run: async (...args) => { dispatched.push(['run', ...args]); return run },
    })
    assert.equal((await ask({ id: 1, op: 'webs' })).ok, true)
    const guard = '[data-user-only]'
    const steps = [{ ref: 'w1.2', action: 'click' }]
    assert.deepEqual(await ask({ id: 2, op: 'snapshot', window: 'w1' }), { id: 2, ok: true, payload: snapshot })
    assert.deepEqual(await ask({ id: 3, op: 'query', selector: 'button' }), { id: 3, ok: true, payload: query })
    assert.deepEqual(await ask({ id: 4, op: 'act', ref: 'w1.2', action: 'click', guard }), { id: 4, ok: true, payload: act })
    assert.deepEqual(await ask({ id: 5, op: 'run', steps, guard }), { id: 5, ok: true, payload: run })
    assert.deepEqual(dispatched, [
      ['snapshot', { window: 'w1' }],
      ['query', { selector: 'button' }],
      ['act', 'w1.2', 'click', null, guard],
      ['run', steps, guard],
    ])
    const refused = ['input', 'eval', 'route', 'unroute', 'clock', 'init', 'reload', 'dialog', 'emulate', 'clipboard', 'drop', 'choose', 'resize']
    for (const op of [...refused, 'console', 'network']) {
      const answer = await ask({ id: 6, op, web: 'notes', code: 'document.cookie' })
      assert.equal(answer.ok, false)
      assert.equal(answer.payload, `${op}: not available in a production session (webs, snapshot, query, act, run)`)
    }
    assert.deepEqual(calls, [])
  })

  test('a dev session answers as before', async () => {
    const { ask } = channel(() => 'Notes')
    assert.deepEqual(await ask({ id: 1, op: 'eval', web: 'notes', code: 'document.title' }), { id: 1, ok: true, payload: { value: 'Notes' } })
  })
})

describe('the guard of act and run', () => {
  test('a production session refuses act and run without one', async () => {
    const { ask } = channel(() => null, true)
    for (const op of ['act', 'run']) {
      const answer = await ask({ id: 9, op, ref: 'w1.2', action: 'click', steps: [] })
      assert.equal(answer.ok, false)
      assert.match(String(answer.payload), new RegExp(`^${op}: a production session needs a guard`))
    }
  })
})

describe('DevChannel.opening', () => {
  test('takes an app, an absolute path or an http(s) link, and says what is wrong with the rest', () => {
    assert.deepEqual(DevChannel.opening({ name: 'notes' }), { name: 'notes', path: null, url: null })
    assert.deepEqual(DevChannel.opening({ path: '/home/u/a/b.md' }), { name: null, path: '/home/u/a/b.md', url: null })
    assert.deepEqual(DevChannel.opening({ name: 'web', url: 'https://example.com/x' }), { name: 'web', path: null, url: 'https://example.com/x' })
    assert.throws(() => DevChannel.opening({}), /give an app \(name\), a path or a url/)
    assert.throws(() => DevChannel.opening({ path: '/a', url: 'https://x' }), /path or url, not both/)
    assert.throws(() => DevChannel.opening({ path: 'a/b' }), /a\/b is not an absolute path/)
    assert.throws(() => DevChannel.opening({ url: 'file:///etc/passwd' }), /only http and https/)
    assert.throws(() => DevChannel.opening({ name: 3 }), /name is a non-empty string/)
  })
})

describe('DevChannel.appearing', () => {
  test('reads the scheme, the glass by name and reduced transparency, and refuses the rest', () => {
    assert.deepEqual(DevChannel.appearing({}), {})
    const given = { scheme: 'dark', glass: 'tinted', reducedTransparency: true }
    assert.deepEqual(DevChannel.appearing(given), { scheme: 'dark', glass: 2, reducedTransparency: true })
    assert.deepEqual(DevChannel.appearing({ scheme: null, glass: 'clear' }), { scheme: null, glass: 0 })
    assert.throws(() => DevChannel.appearing({ scheme: 'dim' }), /scheme is light, dark or null/)
    assert.throws(() => DevChannel.appearing({ glass: 'frosted' }), /glass is one of clear, medium, tinted/)
    assert.throws(() => DevChannel.appearing({ glass: 1 }), /glass is one of/)
    assert.throws(() => DevChannel.appearing({ reducedTransparency: 'on' }), /reducedTransparency is true or false/)
  })
})
