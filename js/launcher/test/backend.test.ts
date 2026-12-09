import assert from 'node:assert/strict'
import { describe, test } from 'node:test'
import { AppBackend, BackendCalls, BackendReload, SharedBackend, type BackendHandle } from '../src/backend/backend.ts'
import { bindNatives } from '../../page/src/sys/natives.ts'
import { NAVIGATION } from '../../page/src/webapp.ts'
import { endGroup, process } from '../../page/src/sys/process.ts'

bindNatives({ host: {}, sys: { platform: 'linux', argv: [], pid: 1, env: () => ({}), stderr: () => undefined } } as never)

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

test('ending a backend group says when something in it outlives SIGKILL', async () => {
  const signals: string[] = []
  bindNatives({ host: {}, sys: { platform: 'linux', argv: [], pid: 1, env: () => ({}), stderr: () => undefined, kill: (_pid: number, signal: string) => signal === '0' || signals.push(signal) > 0 } } as never)
  assert.equal(await endGroup(42, 50), false)
  assert.deepEqual([...new Set(signals)], ['SIGTERM', 'SIGKILL'])
})

describe('the lifetime of an app backend', () => {
  const found = (id: string, lifetime?: 'window' | 'app') =>
    ({ dir: '/pkg', resources: [], app: { id, backend: { entry: `/app/${id}/backend/server.js`, port: 3000, ...(lifetime && { lifetime }) } } }) as never

  test('window (the default): each window has its own backend, started again when the page reloads', () => {
    const one = AppBackend.of(found('notes'))
    const two = AppBackend.of(found('notes', 'window'))
    assert.equal(one.keepsOnReload, false)
    assert.notEqual(one, two)
    assert.equal(SharedBackend.users('notes'), 0)
  })

  test('app: the windows of an app share one backend, kept over reloads, stopped with the last window', async () => {
    bindNatives({ host: {}, sys: { platform: 'linux', argv: [], pid: 1, getuid: () => 1000, remove: () => undefined, env: () => ({ XDG_RUNTIME_DIR: '/nonexistent-acde-test' }), stderr: () => undefined } } as never)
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

describe('what a reload or a navigation does to the backend', () => {
  const handle = (keepsOnReload: boolean, running = true) => {
    const seen = { starts: 0, restarts: 0 }
    const backend = {
      keepsOnReload,
      get running() {
        return running
      },
      init: () => ({}),
      start: () => {
        seen.starts++
        running = true
      },
      restart: async () => void seen.restarts++,
      close: async () => undefined,
    } satisfies BackendHandle
    return { backend, seen }
  }

  test('the page marks a same-origin navigation (location.href, a link, history traversal to another document); a reload has no mark', () => {
    assert.equal(BackendReload.ofPage(NAVIGATION), 'navigation')
    for (const given of [undefined, null, {}, { navigation: 'yes' }, true]) assert.equal(BackendReload.ofPage(given), 'page')
  })

  test('a navigation keeps the backend whatever its lifetime; a reload starts a window backend again', () => {
    for (const keeps of [false, true]) {
      const kept = handle(keeps)
      BackendReload.apply(kept.backend, 'navigation')
      assert.deepEqual(kept.seen, { starts: 1, restarts: 0 }, 'start() of a running backend does nothing')
    }
    const window = handle(false)
    BackendReload.apply(window.backend, 'page')
    assert.deepEqual(window.seen, { starts: 0, restarts: 1 })
    const shared = handle(true)
    BackendReload.apply(shared.backend, 'page')
    assert.deepEqual(shared.seen, { starts: 0, restarts: 0 })
    assert.doesNotThrow(() => BackendReload.apply(null, 'navigation'))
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
  type Spawned = { options: { env: Record<string, string>; route: string }; exit: (code: number | null, signal: number | null) => void; call?: (line: string) => void }
  const spawned: Spawned[] = []
  const said: [string, string][] = []
  const logged: string[] = []
  const natives = (answer = true) => bindNatives({
    host: { log: (_level: number, _target: string, text: string) => void logged.push(text), logEnabled: () => true },
    sys: {
      platform: 'linux', argv: [], pid: 1, getuid: () => 1000, env: () => ({ PATH: '/bin', XDG_RUNTIME_DIR: '/run/test', XDG_DATA_HOME: '/data' }),
      stderr: () => undefined, remove: () => undefined, mkdir: () => undefined, chmod: () => undefined, readDir: () => [], exists: () => false,
      stat: (path: string) => (path === '/bin/node' || path.endsWith('.js') ? { isFile: true, isDirectory: false } : null),
      proxyEnv: () => ({}), kill: () => false, homedir: () => '/home/me', tmpdir: () => '/tmp',
      startAppBackend: (options: Spawned['options'], exit: Spawned['exit'], call: Spawned['call']) => {
        spawned.push({ options, exit, call })
      },
      stopAppBackend: () => undefined,
      ...(answer && { answerAppBackend: (route: string, text: string) => said.push([route, text]) }),
    },
  } as never) ?? Object.assign(process.env, { PATH: '/bin', XDG_RUNTIME_DIR: '/run/test', XDG_DATA_HOME: '/data' })
  const found = { dir: '/pkg', resources: [{ prefix: '/app/notes/backend/', dirs: ['/pkg/backend'] }], app: { id: 'notes', backend: { entry: '/app/notes/backend/server.mjs', port: 3000, lifetime: 'self' } } } as never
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
    assert.equal(window.init().backendRoute, spawned[0]!.options.route)
    assert.deepEqual(events, ['started'])
    spawned[0]!.call!(JSON.stringify({ id: 7, call: 'ping', wait: true }))
    await new Promise((resolve) => setTimeout(resolve, 0))
    assert.deepEqual(said.at(-1), [spawned[0]!.options.route, '{"id":7,"ok":true,"value":"ping"}\n'])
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
    assert.equal(window.running, true)
    const stopping = window.close()
    spawned[0]!.exit(0, null)
    await stopping
    await SharedBackend.stopAll()
  })

  test('a window backend that stopped after crashing comes back when its page navigates', async () => {
    natives()
    spawned.length = 0
    const window = new AppBackend(found)
    window.start()
    assert.equal(spawned.length, 1)
    spawned[0]!.exit(1, null)
    assert.equal(window.running, false)
    BackendReload.apply(window, 'navigation')
    assert.equal(spawned.length, 2)
    assert.equal(window.running, true)
    BackendReload.apply(window, 'navigation')
    assert.equal(spawned.length, 2, 'a running backend is not started twice')
    const stopping = window.close()
    spawned[1]!.exit(0, null)
    await stopping
  })
})

describe('the runtime holds requests while a backend may still come (endAppBackend)', () => {
  type Running = { route: string; exit: (code: number | null, signal: number | null) => void }
  const running: Running[] = []
  const ended: string[] = []
  const bind = () => bindNatives({
    host: { log: () => undefined, logEnabled: () => false },
    sys: {
      platform: 'linux', argv: [], pid: 1, env: () => ({ XDG_DATA_HOME: '/data' }), stderr: () => undefined,
      startAppBackend: (options: { route: string }, exit: Running['exit']) => void running.push({ route: options.route, exit }),
      stopAppBackend: () => running.at(-1)!.exit(0, null),
      endAppBackend: (route: string) => void ended.push(route),
    },
  } as never)
  const found = { dir: '/pkg', resources: [{ prefix: '/app/notes/backend/', dirs: ['/pkg/backend'] }], app: { id: 'notes', backend: { entry: '/app/notes/backend/server.mjs' } } } as never

  test('a reload and a crash keep the route; giving up after repeated crashes ends it', async () => {
    bind()
    running.length = 0
    ended.length = 0
    const window = new AppBackend(found)
    window.start()
    const route = window.init().backendRoute!
    await window.restart()
    assert.equal(running.length, 2)
    assert.deepEqual(ended, [])
    for (let crash = 1; crash <= AppBackend.RESTARTS; crash++) {
      running.at(-1)!.exit(1, null)
      await new Promise((resolve) => setTimeout(resolve, AppBackend.RESTART_MS + 50))
      assert.deepEqual(ended, [])
    }
    assert.equal(running.length, 2 + AppBackend.RESTARTS)
    running.at(-1)!.exit(1, null)
    assert.deepEqual(ended, [route])
    await window.close()
  })

  test('closing the window and a backend that ends by itself end the route', async () => {
    bind()
    running.length = 0
    ended.length = 0
    const window = new AppBackend(found)
    window.start()
    await window.close()
    assert.deepEqual(ended, [window.init().backendRoute])
    const self = new AppBackend(found, null, () => 'end')
    self.start()
    running.at(-1)!.exit(0, null)
    assert.deepEqual(ended, [window.init().backendRoute, self.init().backendRoute])
  })
})
