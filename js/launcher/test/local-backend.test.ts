import assert from 'node:assert/strict'
import { describe, test } from 'node:test'
import { bindNatives } from '../../page/src/sys/natives.ts'
import type { BackendLink } from '../src/manager/manager.ts'
import { DesktopBackend, fromBase64, toBase64, type BackendProcesses, type DesktopBackendTarget } from '../src/local/backend.ts'
import { packageResources } from './package-resources.ts'

const mtimes = new Map<string, number>([['/pkg/dist/backend/main.js', 1]])
const folders: string[] = []
bindNatives({
  host: { logEnabled: () => false, log: () => {} },
  sys: {
    packageResources,
    platform: 'darwin', argv: [], pid: 4242, env: () => ({}), stderr: () => {}, homedir: () => '/home/dev',
    privateDir: (path: string) => {
      if (path === '/tmp/theirs') throw Object.assign(new Error('EACCES: /tmp/theirs: the folder belongs to another user'), { code: 'EACCES' })
      folders.push(`private ${path}`)
    },
    remove: (path: string) => void folders.push(`removed ${path}`),
    // /pkg/escape is a link out of the package
    realpath: (path: string) => {
      const real = path.replace(/^\/pkg\/escape$/, '/etc/passwd')
      if (real !== '/etc/passwd' && !mtimes.has(real) && real !== '/pkg') throw new Error(`no ${path}`)
      return real
    },
    stat: (path: string) => {
      return mtimes.has(path) ? { isFile: true, isDirectory: false, isSymbolicLink: false, size: 1, mtimeMs: mtimes.get(path)!, mode: 0o644 } : null
    },
  },
} as never)

type Spawned = { argv: readonly string[]; env: Record<string, string>; cwd: string; pid: number; exit: (code: number | null, signal: number | null) => void; line: (line: string) => void }
type Frame = Record<string, unknown>

class FakeProcesses implements BackendProcesses {
  readonly spawned: Spawned[] = []
  readonly frames = new Map<number, Frame[]>()
  readonly stopped: number[] = []
  readonly #dead = new Set<number>()

  spawn(argv: readonly string[], env: Record<string, string>, cwd: string, exit: Spawned['exit'], line: Spawned['line']): number {
    const pid = 100 + this.spawned.length
    this.spawned.push({ argv, env, cwd, pid, exit, line })
    return pid
  }

  write(pid: number, line: string): boolean {
    if (this.#dead.has(pid)) return false
    assert.ok(line.endsWith('\n') && !line.slice(0, -1).includes('\n'), 'one frame per line')
    this.frames.set(pid, [...(this.frames.get(pid) ?? []), JSON.parse(line) as Frame])
    return true
  }

  readonly ended: number[] = []
  groupEnds: Promise<boolean> = Promise.resolve(true)
  exitsOnClose = true

  close(pid: number): void {
    this.stopped.push(pid)
    if (this.exitsOnClose) queueMicrotask(() => this.die(pid, 0, null))
  }

  end(pid: number): Promise<boolean> {
    this.ended.push(pid)
    if (!this.#dead.has(pid)) queueMicrotask(() => this.die(pid, null, 15))
    return this.groupEnds
  }

  die(pid: number, code: number | null, signal: number | null): void {
    this.#dead.add(pid)
    this.spawned.find((s) => s.pid === pid)!.exit(code, signal)
  }

  last(): Spawned {
    return this.spawned.at(-1)!
  }

  say(frame: Frame, to = this.last()): void {
    to.line(JSON.stringify(frame))
  }

  take(pid = this.last().pid): Frame[] {
    const frames = this.frames.get(pid) ?? []
    this.frames.set(pid, [])
    return frames
  }
}

const program = { entry: 'dist/backend/main.js', args: ['serve'] }
const peer = { kind: 'service', desktop: 'dopame', package: 'dopame', name: 'assistant', pid: 4242 } as const

function backend(target: DesktopBackendTarget = { dir: '/pkg', program }, env: Record<string, string> = { HOME: '/home/dev', PATH: '/bin', SECRET_TOKEN: 'x', ACDE_DEV: 'outer' }, dev: string | null = '1') {
  const processes = new FakeProcesses()
  const changes: boolean[] = []
  const logs: string[] = []
  const host = new DesktopBackend({
    target: () => target, changed: (up) => void changes.push(up), log: (line) => void logs.push(line), processes, env, settings: { dev, storage: null }, bun: () => '/bin/bun',
    runtimeDir: () => '/run/acde/4242/@b',
  })
  return { host, processes, changes, logs }
}

function served(given = backend()) {
  given.host.start()
  given.processes.say({ type: 'call', id: 1, service: 'backend', method: 'serve', args: [{ roles: ['desktop', 'store'] }] })
  given.processes.take()
  return given
}

async function connected(given = served()) {
  const link = await given.host.connect('desktop', peer, 7)
  const [event] = given.processes.take()
  return { ...given, link, conn: ((event!['event'] as Frame)['conn']) as number }
}

describe('the desktop backend of acdev dev\'s local session (#59)', () => {
  test('runs the program under Bun from the package, with a clean environment and the stdio channel', () => {
    const { host, processes, logs } = backend()
    host.start()
    const { argv, env, cwd } = processes.last()
    assert.deepEqual(argv, ['/bin/bun', '--no-install', '/pkg/dist/backend/main.js', 'serve'], 'a missing package fails, Bun never installs one (#58)')
    assert.equal(cwd, '/pkg')
    assert.deepEqual(env, { HOME: '/home/dev', PATH: '/bin', ACDE_DEV: '1', XDG_RUNTIME_DIR: '/run/acde/4242/@b', ACDE_MANAGER: 'stdio' }, 'only the allowed variables, never SECRET_TOKEN')
    assert.deepEqual(folders.splice(0), ['private /run/acde/4242/@b'], 'its own runtime folder: the session has none')
    assert.equal(host.up, false, 'up only after backend.serve')
    assert.match(logs[0]!, /desktop backend started \(pid 100\)/)
  })

  test('backend.serve brings it up once, answering the development keys; other calls are answered at once', () => {
    const { host, processes, changes } = backend()
    host.start()
    processes.say({ type: 'call', id: 1, service: 'backend', method: 'openWindow', args: [{}] })
    processes.say({ type: 'call', id: 2, service: 'supervisor', method: 'connect', args: [{ versions: [2, 2] }] })
    processes.say({ type: 'call', id: 3, service: 'backend', method: 'serve', args: [{ roles: ['desktop'] }] })
    processes.say({ type: 'call', id: 4, service: 'backend', method: 'serve', args: [{ roles: ['desktop'] }] })
    processes.say({ type: 'call', id: 5, service: 'backend', method: 'setWallImage', args: [{}] })
    processes.say({ type: 'call', id: 6, service: 'approvals', method: 'pending', args: [{}] })
    processes.say({ type: 'call', id: 7, service: 'approvals', method: 'show', args: [{ id: 'a1' }] })
    const answers = processes.take().map((f) => [f['id'], (f['error'] as Frame | undefined)?.['status'] ?? f['ok']])
    assert.deepEqual(answers, [
      [1, 403],
      [2, 503],
      [3, { developer: true, dev: { packages: true, debug: true, relaxed: true }, relogin: [] }],
      [4, 409],
      [5, 501],
      [6, []],
      [7, 404],
    ])
    assert.deepEqual(changes, [true])
    assert.equal(host.up, true)
  })

  test('outside a dev session the session is not a developer one', () => {
    const { processes } = served(backend(undefined, { HOME: '/home/dev' }, null))
    processes.say({ type: 'call', id: 9, service: 'backend', method: 'serve', args: [{}] })
    assert.equal((processes.take()[0]!['error'] as Frame)['status'], 409)
    const fresh = backend(undefined, { HOME: '/home/dev' }, null)
    fresh.host.start()
    fresh.processes.say({ type: 'call', id: 1, service: 'backend', method: 'serve', args: [{}] })
    assert.deepEqual(fresh.processes.take()[0]!['ok'], { developer: false, dev: { packages: false, debug: false, relaxed: false }, relogin: [] })
  })

  test('a connection: the backend hears who asked, bytes go both ways intact, early bytes wait for onData', async () => {
    const { host, processes } = served()
    await assert.rejects(backend().host.connect('desktop', peer, 7), { status: 503, code: 'service_not_running' } as never)
    const link: BackendLink = await host.connect('desktop', peer, 7)
    const [event] = processes.take()
    const conn = (event!['event'] as Frame)['conn'] as number
    assert.deepEqual(event, { type: 'event', event: { type: 'connection', role: 'desktop', peer, conn } })
    assert.equal(link.role, 'desktop')
    const bytes = new Uint8Array([0, 10, 255, 0xe4, 0xbd])
    link.write(bytes)
    link.write('{"hello":"世界"}\n')
    const sent = processes.take().map((f) => fromBase64(f['data'] as string))
    assert.deepEqual([...sent[0]!], [...bytes])
    assert.equal(new TextDecoder().decode(sent[1]), '{"hello":"世界"}\n')
    processes.say({ type: 'data', conn, data: toBase64(new TextEncoder().encode('early\n')) })
    const heard: string[] = []
    link.onData((chunk) => heard.push(new TextDecoder().decode(chunk)))
    processes.say({ type: 'data', conn, data: toBase64(new TextEncoder().encode('later\n')) })
    assert.deepEqual(heard, ['early\n', 'later\n'])
  })

  test('closing from either side ends it once; a service that ends closes its connections', async () => {
    const { host, processes, link, conn } = await connected()
    let closes = 0
    link.onClose(() => closes++)
    processes.say({ type: 'end', conn })
    link.close()
    assert.equal(closes, 1)
    assert.throws(() => link.write('x'), { code: 'closed' } as never)
    assert.deepEqual(processes.take(), [], 'the backend closed it: nothing to tell it')
    const other = await host.connect('desktop', peer, 7)
    const otherConn = (processes.take()[0]!['event'] as Frame)['conn']
    let ended = false
    other.onClose(() => (ended = true))
    host.forget(7)
    assert.ok(ended)
    assert.deepEqual(processes.take(), [{ type: 'end', conn: otherConn }])
    let late = false
    other.onClose(() => (late = true))
    assert.ok(late, 'onClose after the end is called at once')
  })

  test('a runtime folder the session made goes when it ends; one the session has is kept and not touched', async () => {
    const own = served()
    folders.length = 0
    own.processes.die(100, 0, null)
    assert.deepEqual(folders.splice(0), ['removed /run/acde/4242/@b'])
    await own.host.stop()
    const linux = backend(undefined, { HOME: '/home/dev', XDG_RUNTIME_DIR: '/run/user/1000' })
    linux.host.start()
    assert.equal(linux.processes.last().env['XDG_RUNTIME_DIR'], '/run/user/1000')
    linux.processes.die(100, 0, null)
    assert.deepEqual(folders.splice(0), [])
    await linux.host.stop()
  })

  test('a runtime folder that is not this user\'s private one (a link, open to others) is refused, and nothing starts', () => {
    const processes = new FakeProcesses()
    const logs: string[] = []
    const host = new DesktopBackend({
      target: () => ({ dir: '/pkg', program }), changed: () => {}, log: (line) => void logs.push(line), processes, env: { HOME: '/home/dev' },
      settings: { dev: null, storage: null }, bun: () => '/bin/bun', runtimeDir: () => '/tmp/theirs',
    })
    host.start()
    assert.equal(processes.spawned.length, 0)
    assert.match(logs.at(-1)!, /not started: its runtime folder \/tmp\/theirs is not a private folder of this user .*: EACCES: \/tmp\/theirs: the folder belongs to another user/)
  })

  test('when it exits, services see it down, connections end, and it starts again after a pause', async () => {
    const { host, processes, link, changes, logs } = await connected()
    let closed = false
    link.onClose(() => (closed = true))
    processes.die(100, 1, null)
    assert.equal(host.up, false)
    assert.deepEqual(changes, [true, false])
    assert.ok(closed)
    assert.match(logs.at(-1)!, /desktop backend ended \(exit 1\); starting it again in 1000 ms/)
    await host.stop()
    assert.equal(processes.spawned.length, 1, 'stop cancels the pending start')
  })

  test('what it left in its process group when it exited is ended before it starts again (#70)', async () => {
    const { host, processes, logs } = served()
    let groupEnded!: (ended: boolean) => void
    processes.groupEnds = new Promise((done) => (groupEnded = done))
    processes.die(100, 1, null)
    assert.deepEqual(processes.ended, [100], 'the group of the backend that exited is ended')
    await new Promise((later) => setTimeout(later, 1100))
    assert.equal(processes.spawned.length, 1, 'not started again while its old group is still ending')
    groupEnded(false)
    await new Promise((later) => setTimeout(later, 0))
    assert.equal(processes.spawned.length, 2, 'started again once the old group is gone')
    assert.ok(logs.some((line) => /processes of its group \(100\) outlived SIGKILL/.test(line)), 'a group that outlives SIGKILL is said')
    processes.groupEnds = Promise.resolve(true)
    await host.stop()
  })

  test('a stop waits for the process group of a backend that exited on its own, so a reload never overlaps the two', async () => {
    const { host, processes } = served()
    let groupEnded!: (ended: boolean) => void
    processes.groupEnds = new Promise((done) => (groupEnded = done))
    processes.die(100, 1, null)
    let stopped = false
    const stopping = host.stop().then(() => (stopped = true))
    await new Promise((later) => setTimeout(later, 0))
    assert.equal(stopped, false)
    groupEnded(true)
    await stopping
    assert.equal(processes.spawned.length, 1, 'the cancelled restart does not come back')
  })

  test('a stop ends what is left of its group as soon as it exits, and the whole group when it ignores its closed stdin', async () => {
    const quick = served()
    const at = Date.now()
    await quick.host.stop()
    assert.deepEqual([quick.processes.stopped, quick.processes.ended], [[100], [100]])
    assert.ok(Date.now() - at < 1000, 'no grace period once it has exited')
    const stubborn = served()
    stubborn.processes.exitsOnClose = false
    const started = Date.now()
    await stubborn.host.stop()
    assert.deepEqual(stubborn.processes.ended, [100])
    assert.ok(Date.now() - started >= 2900, 'its group is signalled after the 3 s it has to end on its own')
  })

  test('stop closes its stdin and waits for it; a reload starts it again only when the program changed', async () => {
    const { host, processes } = served()
    await host.reload()
    assert.equal(processes.spawned.length, 1, 'the same program: kept')
    mtimes.set('/pkg/dist/backend/main.js', 2)
    await host.reload()
    assert.deepEqual(processes.stopped, [100])
    assert.equal(processes.spawned.length, 2)
    await host.stop()
    assert.deepEqual(processes.stopped, [100, 101])
    assert.equal(host.up, false)
  })

  test('a program that is missing or leads out of the package is not started, and says why once', async () => {
    const missing = backend({ dir: '/pkg', program: { entry: 'dist/backend/gone.js' } })
    missing.host.start()
    assert.equal(missing.processes.spawned.length, 0)
    assert.match(missing.logs[0]!, /no backend.program.entry dist\/backend\/gone.js in \/pkg/)
    const escape = backend({ dir: '/pkg', program: { entry: 'escape' } })
    escape.host.start()
    assert.equal(escape.processes.spawned.length, 0)
    assert.match(escape.logs[0]!, /leads out of the package \(\/etc\/passwd\)/)
    const none = backend({ dir: '/pkg', program: null })
    none.host.start()
    assert.equal(none.processes.spawned.length, 0)
    await assert.rejects(none.host.connect('desktop', peer, 7), { status: 501, code: 'unsupported' } as never)
  })

  test('a line that is not a frame is logged and dropped', () => {
    const { processes, logs } = served()
    processes.last().line('console output that should have gone to stderr')
    assert.match(logs.at(-1)!, /a line that is not a frame on its channel: console output/)
  })
})

