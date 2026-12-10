import assert from 'node:assert/strict'
import { describe, test } from 'node:test'
import { AppBackend, BackendCalls, BackendPlace, BackendReload, SharedBackend, type BackendHandle } from '../src/backend/backend.ts'
import { bindNatives } from '../../page/src/sys/natives.ts'
import { NAVIGATION } from '../../page/src/webapp.ts'
import { LaunchArgs } from '../src/args.ts'
import { BackendKeeper } from '../src/manager/keeper.ts'
import { BackendCallArgs, sessionMessageBox } from '../src/backend/calls.ts'
import { NO_SETTINGS } from '../../page/src/sys/settings.ts'
import { endGroup, process } from '../../page/src/sys/process.ts'

bindNatives({ host: {}, sys: { platform: 'linux', argv: [], pid: 1, env: () => ({}), stderr: () => undefined } } as never)

describe('the debugger of an app backend', () => {
  test('only a dev session that names a port asks for one: 0 is any free port, anything else is refused', () => {
    assert.equal(BackendPlace.inspector({ dev: null, inspectBackend: null }), null)
    assert.equal(BackendPlace.inspector({ dev: null, inspectBackend: '9229' }), null)
    assert.equal(BackendPlace.inspector({ dev: '/tmp/dev.sock', inspectBackend: null }), null)
    assert.equal(BackendPlace.inspector({ dev: '/tmp/dev.sock', inspectBackend: '9229' }), 9229)
    assert.equal(BackendPlace.inspector({ dev: '/tmp/dev.sock', inspectBackend: '0' }), 0)
    for (const bad of ['', '70000', '-1', '127.0.0.1:9229', 'yes']) {
      assert.match(String(BackendPlace.inspector({ dev: '1', inspectBackend: bad })), /is not a port \(0 to 65535\); no debugger$/)
    }
  })

  test('the inspector flag goes right after bun or node, on the loopback address only', () => {
    const bun = ['/usr/bin/bun', '--preload', '/a/acde-listen.js', '/a/server.js']
    assert.deepEqual(BackendPlace.inspected(bun, null), bun)
    assert.deepEqual(BackendPlace.inspected(bun, 0), ['/usr/bin/bun', '--inspect=127.0.0.1:0', '--preload', '/a/acde-listen.js', '/a/server.js'])
    const node = ['/usr/bin/node', '--import', 'file:///a/acde-listen.js', '/a/server.js']
    assert.deepEqual(BackendPlace.inspected(node, 9229), ['/usr/bin/node', '--inspect=127.0.0.1:9229', '--import', 'file:///a/acde-listen.js', '/a/server.js'])
    assert.equal(BackendPlace.mode(BackendPlace.inspected(node, 9229)), 'channel')
  })
})

function group(survivesTerm: boolean): { signals: string[] } {
  const seen = { signals: [] as string[] }
  let members = 2
  const kill = (pid: number, signal: string) => {
    assert.equal(pid, -42, 'the whole group is signalled')
    if (signal === '0') return members > 0
    seen.signals.push(signal)
    if (signal === 'SIGKILL' || !survivesTerm) members = 0
    else members = 1
    return true
  }
  bindNatives({ host: {}, sys: { platform: 'linux', argv: [], pid: 1, env: () => ({}), stderr: () => undefined, kill } } as never)
  return seen
}

test('ending a backend group: SIGTERM, then SIGKILL for whatever in it outlives the grace period', async () => {
  const stubborn = group(true)
  await endGroup(42, 100)
  assert.deepEqual(stubborn.signals, ['SIGTERM', 'SIGKILL'], 'a child that ignores SIGTERM is killed even after the backend is gone')

  const polite = group(false)
  assert.equal(await endGroup(42, 100), true)
  assert.deepEqual(polite.signals, ['SIGTERM'])
})

test("an app backend gets the session's temp folder and places, so its own paths are the ones the runtime gives pages", () => {
  const session: Record<string, string> = {
    HOME: '/Users/me', PATH: '/bin', TMPDIR: '/var/folders/x/T/', ACDE_PLACES: '/elsewhere', XDG_DOCUMENTS_DIR: '/Users/me/Dopame/Documents',
    XDG_DOWNLOAD_DIR: '/Users/me/Dopame/Downloads', ACDE_DEV: '1', SECRET_TOKEN: 'no', XDG_CONFIG_HOME: '/Users/me/.config',
  }
  assert.deepEqual(BackendPlace.session((key) => session[key], '/Users/me/Dopame'), {
    HOME: '/Users/me', PATH: '/bin', TMPDIR: '/var/folders/x/T/', ACDE_PLACES: '/Users/me/Dopame', XDG_DOCUMENTS_DIR: '/Users/me/Dopame/Documents',
    XDG_DOWNLOAD_DIR: '/Users/me/Dopame/Downloads',
  })
})

test('ending a backend group says when something in it outlives SIGKILL', async () => {
  const signals: string[] = []
  const kill = (_pid: number, signal: string) => signal === '0' || signals.push(signal) > 0
  bindNatives({ host: {}, sys: { platform: 'linux', argv: [], pid: 1, env: () => ({}), stderr: () => undefined, kill } } as never)
  assert.equal(await endGroup(42, 50), false)
  assert.deepEqual([...new Set(signals)], ['SIGTERM', 'SIGKILL'])
})

describe('the lifetime of an app backend', () => {
  const found = (id: string, lifetime?: 'window' | 'app') =>
    ({ dir: '/pkg', resources: [], app: { id, backend: { entry: `/app/${id}/backend/server.js`, port: 3000, ...(lifetime && { lifetime }) } } }) as never
  const runtime = () => bindNatives({ host: {}, sys: {
    platform: 'linux', argv: [], pid: 1, getuid: () => 1000, remove: () => undefined, env: () => ({ XDG_RUNTIME_DIR: '/nonexistent-acde-test' }),
    stderr: () => undefined,
  } } as never)

  test('window (the default): the windows of an app share one backend; a reload starts it again only while it serves that one window', async () => {
    runtime()
    const one = AppBackend.of(found('notes'))
    assert.equal(one.keepsOnReload, false)
    const two = AppBackend.of(found('notes', 'window'))
    assert.equal(SharedBackend.users('notes'), 2)
    assert.equal(one.keepsOnReload, true, 'a reload in one window does not take the backend from the other')
    await one.close()
    assert.equal(two.keepsOnReload, false)
    await two.close()
    assert.equal(SharedBackend.users('notes'), 0)
  })

  test('a session that names the socket folder (ACDE_APP_SOCKETS) gets it for every app; the folder stays, only its sockets go', () => {
    const removed: string[] = []
    bindNatives({ host: {}, sys: {
      platform: 'linux', argv: [], pid: 1, getuid: () => 1000, env: () => ({}), stderr: () => undefined,
      readDir: () => ['3000.sock'], remove: (path: string) => void removed.push(path),
    } } as never)
    process.env['ACDE_APP_SOCKETS'] = '/run/acde/app/sockets'
    try {
      assert.equal(BackendPlace.socketDir('notes'), '/run/acde/app/sockets')
      BackendPlace.clearSockets('notes')
      assert.deepEqual(removed, ['/run/acde/app/sockets/3000.sock'])
    } finally {
      delete process.env['ACDE_APP_SOCKETS']
    }
  })

  test('app: the windows of an app share one backend, kept over reloads, stopped with the last window', async () => {
    runtime()
    const first = AppBackend.of(found('editor', 'app'))
    const second = AppBackend.of(found('editor', 'app'))
    assert.equal(first.keepsOnReload, true)
    assert.equal(SharedBackend.users('editor'), 2)
    await first.close()
    await first.close()
    assert.equal(SharedBackend.users('editor'), 1)
    await second.close()
    assert.equal(SharedBackend.users('editor'), 0)
    const again = AppBackend.of(found('editor', 'app'))
    assert.equal(SharedBackend.users('editor'), 1)
    await again.close()
  })
})

describe('an instance whose session runs the backend (ACDE_APP_BACKEND=shared)', () => {
  test('starts none, keeps nothing over reloads and reaches the socket folder the session names', async () => {
    process.env['ACDE_APP_BACKEND'] = 'shared'
    process.env['ACDE_APP_SOCKETS'] = '/run/acde/app/sockets'
    try {
      const found = { dir: '/pkg', resources: [], app: { id: 'board', backend: { entry: '/app/board/backend/server.js', port: 3000 } } } as never
      const backend = AppBackend.of(found)
      assert.deepEqual([backend.running, backend.keepsOnReload], [true, true])
      assert.deepEqual(backend.init(), { sockets: '/run/acde/app/sockets' })
      assert.equal(SharedBackend.users('board'), 0)
      await backend.restart()
      await backend.close()
    } finally {
      delete process.env['ACDE_APP_BACKEND']
      delete process.env['ACDE_APP_SOCKETS']
    }
  })
})

describe('what a reload does to the backend', () => {
  const handle = (keepsOnReload: boolean, running = true) => {
    const restarts: unknown[] = []
    const backend = { keepsOnReload, running, restart: async (found?: unknown) => void restarts.push(found ?? null) } as unknown as BackendHandle
    return { backend, restarts }
  }

  test('a page reload (the page, the dev driver): a window backend starts again, one the app shares keeps running', () => {
    const window = handle(false)
    BackendReload.apply(window.backend, 'page')
    assert.equal(window.restarts.length, 1)
    const shared = handle(true)
    BackendReload.apply(shared.backend, 'page')
    assert.deepEqual(shared.restarts, [])
    const stopped = handle(true, false)
    BackendReload.apply(stopped.backend, 'page')
    assert.equal(stopped.restarts.length, 1)
  })

  test('acde dev: a backend the build changed starts again whatever its lifetime; one it left alone keeps running', () => {
    const found = { app: { id: 'notes' } } as never
    for (const keeps of [false, true]) {
      const built = handle(keeps)
      BackendReload.apply(built.backend, 'built', found)
      assert.deepEqual(built.restarts, [found])
      const same = handle(keeps)
      BackendReload.apply(same.backend, 'same', found)
      assert.deepEqual(same.restarts, [])
    }
    const down = handle(false, false)
    BackendReload.apply(down.backend, 'same')
    assert.equal(down.restarts.length, 1)
    assert.doesNotThrow(() => BackendReload.apply(null, 'built'))
  })

  test('a same-origin navigation (location.href, a link, history traversal to another document) keeps a window backend; a reload does not', () => {
    assert.equal(BackendReload.ofPage(NAVIGATION), 'navigation')
    for (const given of [undefined, null, {}, { navigation: 'yes' }, true]) assert.equal(BackendReload.ofPage(given), 'page')
    for (const keeps of [false, true]) {
      const window = handle(keeps)
      BackendReload.apply(window.backend, 'navigation')
      assert.deepEqual(window.restarts, [])
    }
    const window = handle(false)
    BackendReload.apply(window.backend, BackendReload.ofPage(undefined))
    assert.equal(window.restarts.length, 1)
    const down = handle(false, false)
    BackendReload.apply(down.backend, 'navigation')
    assert.equal(down.restarts.length, 1, 'a backend that is not running starts on a navigation too')
  })
})

describe('the call link of an app backend (ACDE_APP_CALLS=fd)', () => {
  const answers: [string, boolean][] = []
  const answer = (text: string, waiting: boolean) => void answers.push([text, waiting])
  const reported: string[] = []
  const report = (line: string) => void reported.push(line)
  const settle = () => new Promise((resolve) => setTimeout(resolve, 0))

  test('a call is answered on the fd the backend waits on, with its value or its error', async () => {
    answers.length = 0
    const host = {
      call: (name: string, args: Readonly<Record<string, unknown>>) => {
        if (name === 'fails') throw Object.assign(new Error('no'), { status: 403, code: 'forbidden' })
        return { name, args }
      },
    }
    BackendCalls.take(JSON.stringify({ id: 1, call: 'choose', args: { kind: 'open' }, wait: true }), host, answer, report)
    BackendCalls.take(JSON.stringify({ id: 2, call: 'fails' }), host, answer, report)
    BackendCalls.take(JSON.stringify({ id: 3, call: 'open', args: [1] }), host, answer, report)
    await settle()
    assert.deepEqual(answers.map(([text, waiting]) => [JSON.parse(text), waiting, text.endsWith('\n')]), [
      [{ id: 1, ok: true, value: { name: 'choose', args: { kind: 'open' } } }, true, true],
      [{ id: 2, ok: false, error: { message: 'no', code: 'forbidden', status: 403 } }, false, true],
      [{ id: 3, ok: true, value: { name: 'open', args: {} } }, false, true],
    ])
  })

  test('lines that are not calls are reported and left unanswered; without a host every call is refused', async () => {
    answers.length = 0
    reported.length = 0
    BackendCalls.take('not json', null, answer, report)
    BackendCalls.take(JSON.stringify({ call: 'x' }), null, answer, report)
    BackendCalls.take(JSON.stringify({ id: 4, call: 'choose', wait: true }), null, answer, report)
    await settle()
    assert.equal(reported.length, 2)
    assert.equal(answers.length, 1)
    assert.deepEqual(JSON.parse(answers[0]![0]).error.code, 'unsupported')
  })
})

describe('an app whose backend lives by itself (lifetime: self)', () => {
  type Spawned = { argv: readonly string[]; options: { env: Record<string, string>; calls?: boolean }; exit: (code: number | null, signal: number | null) => void; call?: (line: string) => void }
  const spawned: Spawned[] = []
  const said: [number, string, boolean][] = []
  let pid = 100
  const logged: string[] = []
  const natives = (answer = true) => bindNatives({
    host: { log: (_level: number, _target: string, text: string) => void logged.push(text), logEnabled: () => true },
    sys: {
      platform: 'linux', argv: [], pid: 1, getuid: () => 1000, env: () => ({ PATH: '/bin', XDG_RUNTIME_DIR: '/run/test', XDG_DATA_HOME: '/data' }),
      stderr: () => undefined, remove: () => undefined, mkdir: () => undefined, chmod: () => undefined, readDir: () => [], exists: () => false,
      stat: (path: string) => (path === '/bin/node' || path.endsWith('.js') ? { isFile: true, isDirectory: false } : null),
      proxyEnv: () => ({}), settings: () => NO_SETTINGS, kill: () => false, homedir: () => '/home/me', tmpdir: () => '/tmp',
      spawn: (argv: readonly string[], options: Spawned['options'], exit: Spawned['exit'], _out: unknown, call?: Spawned['call']) => {
        spawned.push({ argv, options, exit, ...(call && { call }) })
        return ++pid
      },
      ...(answer && { answer: (to: number, text: string, waiting: boolean) => said.push([to, text, waiting]) > 0 }),
    },
  } as never) ?? Object.assign(process.env, { PATH: '/bin', XDG_RUNTIME_DIR: '/run/test', XDG_DATA_HOME: '/data' })
  const found = { dir: '/pkg', resources: [{ prefix: '/app/notes/', dirs: ['/pkg/web'] }], app: { id: 'notes', backend: { entry: '/app/notes/server.js', port: 3000, runtime: 'node', lifetime: 'self' } } } as never
  const events: string[] = []
  const host = { call: (name: string) => name, started: () => void events.push('started'), ended: () => void events.push('ended') }

  test('it gets the call link, outlives its last window, and its own exit ends the app', async () => {
    natives()
    spawned.length = 0
    events.length = 0
    const window = AppBackend.of(found, host)
    window.start()
    assert.deepEqual(logged.filter((line) => line.includes('not started')), [])
    assert.equal(spawned.length, 1)
    assert.equal(spawned[0]!.options.calls, true)
    assert.equal(spawned[0]!.options.env['ACDE_APP_CALLS'], 'fd')
    assert.deepEqual(events, ['started'])
    spawned[0]!.call!(JSON.stringify({ id: 7, call: 'ping', wait: true }))
    await new Promise((resolve) => setTimeout(resolve, 0))
    assert.deepEqual(said.at(-1), [pid, '{"id":7,"ok":true,"value":"ping"}\n', true])
    await window.close()
    assert.equal(SharedBackend.alone('notes'), true)
    assert.deepEqual(events, ['started'])
    const again = AppBackend.of(found, host)
    again.start()
    assert.equal(spawned.length, 1)
    assert.equal(SharedBackend.alone('notes'), false)
    await again.close()
    spawned[0]!.exit(0, null)
    assert.deepEqual(events, ['started', 'ended'])
    assert.equal(SharedBackend.users('notes'), 0)
    assert.equal(SharedBackend.alone('notes'), false)
  })

  test('a crash ends it too (an Electron app is its main process), and the session stops the ones left without windows', async () => {
    natives()
    spawned.length = 0
    events.length = 0
    const window = AppBackend.of(found, host)
    window.start()
    spawned[0]!.exit(null, 11)
    await new Promise((resolve) => setTimeout(resolve, 600))
    assert.equal(spawned.length, 1)
    assert.deepEqual(events, ['started', 'ended'])
    await window.close()
    const next = AppBackend.of(found, host)
    next.start()
    await next.close()
    assert.equal(SharedBackend.alone('notes'), true)
    const stopping = SharedBackend.stopAll()
    spawned[1]!.exit(null, 15)
    await stopping
    assert.deepEqual(events, ['started', 'ended', 'started', 'ended'])
    assert.equal(SharedBackend.alone('notes'), false)
  })

  test('the session ends: a self backend stops even while a window still holds it', async () => {
    natives()
    spawned.length = 0
    events.length = 0
    const window = AppBackend.of(found, host)
    window.start()
    const stopping = SharedBackend.stopAll()
    spawned[0]!.exit(null, 15)
    await stopping
    assert.deepEqual(events, ['started', 'ended'])
    assert.equal(SharedBackend.users('notes'), 0)
    await window.close()
  })

  test('a runtime without the call link (or Windows) starts it without one', async () => {
    natives(false)
    spawned.length = 0
    const window = AppBackend.of(found, host)
    window.start()
    assert.equal(spawned[0]!.options.calls, undefined)
    assert.equal(spawned[0]!.options.env['ACDE_APP_CALLS'], undefined)
    const stopping = window.close()
    spawned[0]!.exit(0, null)
    await stopping
    await SharedBackend.stopAll()
  })
})

describe('the process that keeps an app backend for its session (launcher backend <id>)', () => {
  test('is a launcher kind of its own that names its app', () => {
    assert.deepEqual([LaunchArgs.parse(['backend', 'board']).kind, LaunchArgs.parse(['backend', 'board']).app], ['backend', 'board'])
    assert.throws(() => LaunchArgs.parse(['backend']), /backend needs an id or a folder/)
  })

  test('takes only a backend welcome for an app that has a backend', () => {
    const welcome = (kind: string, backend: unknown) =>
      ({ kind, dir: '/pkg', resources: [], app: { id: 'board', ...(backend !== undefined && { backend }) } }) as never
    assert.equal(BackendKeeper.found(welcome('backend', { entry: '/server.js', port: 3000 })).app.id, 'board')
    assert.throws(() => BackendKeeper.found(welcome('app', { entry: '/server.js', port: 3000 })), /started this process as app, not backend/)
    assert.throws(() => BackendKeeper.found(welcome('backend', undefined)), /no app with a backend/)
  })
})

describe("a backend's message box in a session with a manager", () => {
  const box = BackendCallArgs.messageBox({
    type: 'warning', title: 'Dropped', message: 'Save changes?', detail: 'They are lost otherwise.',
    buttons: ['Save', "Don't save", 'Cancel'], defaultId: 0, cancelId: 2, checkboxLabel: 'Do not ask again',
  })

  test('asks window.dialog with button ids and the checkbox, and maps the answer back to Electron indices', async () => {
    const asked: unknown[] = []
    const ask = sessionMessageBox({ call: async (service, method, args) => {
      asked.push([service, method, args])
      return { button: 'b1', checked: { checkbox: true } }
    } })
    assert.deepEqual(await ask(box), { response: 1, checkboxChecked: true })
    assert.deepEqual(asked, [['window', 'dialog', [{
      kind: 'message', icon: 'warning', message: 'Save changes?', detail: 'They are lost otherwise.',
      buttons: [{ id: 'b0', label: 'Save' }, { id: 'b1', label: "Don't save" }, { id: 'b2', label: 'Cancel' }],
      defaultButton: 'b0', cancelButton: 'b2', checkboxes: [{ id: 'checkbox', label: 'Do not ask again', checked: false }],
    }]]])
  })

  test('a box without a checkbox or detail sends neither; an answer naming no button of the box is an error', async () => {
    const plain = BackendCallArgs.messageBox({ message: 'Done' })
    let sent: Record<string, unknown> = {}
    const ask = sessionMessageBox({ call: async (_service, _method, args) => {
      sent = args[0] as Record<string, unknown>
      return { button: 'b0', checked: {} }
    } })
    assert.deepEqual(await ask(plain), { response: 0, checkboxChecked: false })
    assert.deepEqual([sent['checkboxes'], sent['detail'], sent['buttons']], [undefined, undefined, [{ id: 'b0', label: 'OK' }]])
    const wrong = sessionMessageBox({ call: async () => ({ button: 'b7', checked: {} }) })
    await assert.rejects(() => wrong(plain), { status: 502, code: 'bad_answer' })
  })

  test('a box outside the limits of the dialog contract (MESSAGE_BOX) is refused before the session is asked', () => {
    const refused = (args: Record<string, unknown>) => assert.throws(() => BackendCallArgs.messageBox(args), { status: 400, code: 'bad_request' })
    refused({ message: 'm', buttons: [] })
    refused({ message: 'm', buttons: Array.from({ length: 9 }, (_, at) => `b${at}`) })
    refused({ message: 'm', buttons: [''] })
    refused({ message: 'm', buttons: ['x'.repeat(129)] })
    refused({ message: 'm', checkboxLabel: 'x'.repeat(257) })
    refused({ message: '字'.repeat(22000) })
    assert.equal(BackendCallArgs.messageBox({ message: 'm', buttons: Array.from({ length: 8 }, () => '按'.repeat(128)) }).buttons.length, 8)
  })

  test("the session's refusal (no window of the app) reaches the backend as it is", async () => {
    const refused = Object.assign(new Error('no window'), { status: 409, code: 'no_window' })
    const ask = sessionMessageBox({ call: async () => Promise.reject(refused) })
    await assert.rejects(() => ask(box), refused)
  })
})
