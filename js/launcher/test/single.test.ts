import assert from 'node:assert/strict'
import { describe, test } from 'node:test'
import { Manifest, type AppManifest } from '@acde/api/manifest'
import { bindNatives } from '../../page/src/sys/natives.ts'
import type { ShellEvent } from '../src/app/events.ts'
import type { Session } from '../src/manager/manager.ts'
import type { Grant, GrantOptions, LauncherShell } from '../src/shell.ts'
import type { Seat, SeatedLauncher } from '../src/local/session.ts'
import { SingleSession } from '../src/single/session.ts'
import { packageResources } from './package-resources.ts'

const logged: string[] = []
bindNatives({
  host: { logEnabled: () => false, log: () => {} },
  sys: { platform: 'darwin', argv: [], pid: 4242, env: () => ({}), stderr: (line: string) => void logged.push(line), packageResources },
} as never)

const manifest = (extra: object = {}): AppManifest => {
  const app = Manifest.app({ id: 'notes', label: 'Notes', icon: 'apps', entry: '/index.html', requests: ['edit-note'], capabilities: { open: ['notes'], openFiles: true }, ...extra })
  if (typeof app === 'string') throw new Error(app)
  return app
}

const sessionOf = (app: AppManifest): Session => ({
  kind: 'app', found: { dir: '/work/notes', app, resources: [{ prefix: '/', dirs: ['/work/notes/'] }] }, page: null, resources: [], label: app.label,
  heapMb: undefined, tier: null, grants: {} as never, request: null, services: {}, own: false, lock: false, confirm: false, greeter: false, path: null,
})

class FakeShell {
  readonly events: ShellEvent[] = []
  readonly granted: GrantOptions[] = []
  readonly released: number[] = []
  readonly focused: number[] = []
  readonly handed: string[] = []
  readonly responses: [number, boolean, string][] = []
  rows: { id: number; window: number; focus: boolean }[] = []
  #wake: (() => void) | null = null
  #next = 1 << 20

  get shell(): LauncherShell {
    return {
      pump: () => this.events.splice(0),
      onEvents: (callback: () => void) => {
        this.#wake = callback
      },
      grant: (options: GrantOptions): Grant => {
        this.granted.push(options)
        const window = options.window ?? this.#next++
        this.rows.push({ id: window, window, focus: false })
        return { window, token: BigInt(window) }
      },
      release: (window: number) => {
        this.released.push(window)
        this.rows = this.rows.filter((r) => r.window !== window)
      },
      focus: (window: number) => void this.focused.push(window),
      windows: () => this.rows as never,
      devRespond: (id: number, ok: boolean, payload: string) => void this.responses.push([id, ok, payload]),
      openDefault: async (url: string) => void this.handed.push(url),
      close: () => {},
    } as unknown as LauncherShell
  }

  emit(event: ShellEvent): void {
    this.events.push(event)
    this.#wake?.()
  }
}

class FakeLauncher implements SeatedLauncher {
  window = 0
  readonly seen: ShellEvent[] = []
  readonly told: Record<string, unknown>[] = []
  readonly delivered: (Record<string, unknown> | null)[] = []
  readonly closes: boolean[] = []
  readonly ended: Promise<number>
  #end: ((code: number) => void) | null = null

  constructor(readonly session: Session, readonly seat: Seat) {
    this.ended = new Promise((resolve) => {
      this.#end = resolve
    })
    seat.shell.onEvents(() => this.seen.push(...seat.shell.pump()))
  }

  start(): void {
    this.window = this.seat.shell.grant(this.seat.grant!()).window
  }

  run(): Promise<number> {
    return this.ended
  }

  end(code = 0): void {
    this.#end?.(code)
  }

  close(force: boolean): Promise<boolean> {
    this.closes.push(force)
    this.end(0)
    return Promise.resolve(true)
  }

  devAnswer(request: Record<string, unknown>): Promise<unknown> {
    if (request['op'] !== 'webs') return Promise.resolve({ op: request['op'] })
    const id = this.session.found!.app.id
    return Promise.resolve({ webs: [{ name: `${id}#${this.session.instance}`, app: id, kind: 'app', window: this.window, title: this.session.label }] })
  }

  page() {
    return { window: this.window, rpc: null, record: { kind: 'web' as const, app: this.session.found!.app.id, title: this.session.label } }
  }

  tell(event: Record<string, unknown> & { type: string }): void {
    this.told.push(event)
  }

  deliver(request: Record<string, unknown> | null): void {
    this.delivered.push(request)
  }

  opens(service: string, method: string, args: readonly unknown[]): Promise<unknown> {
    return Promise.resolve().then(() => this.seat.opens!(service, method, args))
  }
}

const tick = () => new Promise((resolve) => setTimeout(resolve, 0))

async function single(app: AppManifest = manifest({ multiple: true })) {
  const fake = new FakeShell()
  const launchers: FakeLauncher[] = []
  const session = new SingleSession({
    shell: fake.shell,
    session: () => sessionOf(app),
    launcher: (given, seat) => {
      const launcher = new FakeLauncher(given, seat)
      launchers.push(launcher)
      return launcher
    },
  })
  const running = session.run()
  await tick()
  return { fake, launchers, session, running, main: launchers[0]! }
}

describe('a single-app session (acdev dev / acdev test of one app) opens more windows of that app (#49, #50)', () => {
  test('the first window fills the host window; its launcher runs standalone and may open windows when the app is multiple', async () => {
    const { fake, main, session, running } = await single()
    assert.deepEqual(fake.granted[0], { window: 1, mode: 'fullscreen', host: true })
    assert.deepEqual([main.window, main.seat.mode, typeof main.seat.opens], [1, 'standalone', 'function'])
    session.end(0)
    assert.equal(await running, 0)
    assert.deepEqual(main.closes, [true])
  })

  test('apps.open of the app itself with newWindow opens a second free window at a page; without newWindow the request goes to the running window', async () => {
    const { fake, launchers, main, session } = await single()
    const opened = (await main.opens('apps', 'open', ['notes', { kind: 'edit-note', note: 'todo' }, { newWindow: true, path: '/note.html?id=2', size: [400, 300] }])) as Record<string, unknown>
    const second = launchers[1]!
    assert.deepEqual([opened['app'], opened['window'], opened['instance'], opened['pid']], ['notes', second.window, 2, 4242])
    assert.deepEqual(fake.granted[1], { mode: 'free', size: [400, 300] })
    assert.deepEqual([second.session.path, second.session.request, second.session.instance], ['/note.html?id=2', { kind: 'edit-note', note: 'todo' }, 2])
    const again = (await main.opens('apps', 'open', ['notes', { kind: 'edit-note', note: 'x' }])) as Record<string, unknown>
    assert.deepEqual([again['running'], again['window']], [true, 1])
    assert.deepEqual(main.delivered, [{ kind: 'edit-note', note: 'x' }])
    assert.deepEqual(fake.focused, [1])
    await main.opens('apps', 'open', ['notes', null, { newWindow: true, parent: second.window, modal: true }])
    assert.deepEqual(fake.granted[2], { mode: 'free', parent: second.window, modal: true })
    session.end(0)
  })

  test('apps.open refusals: kinds the app does not accept, other apps, files by type, a page with a fragment, a parent that is not the app\'s', async () => {
    const { main, launchers, session } = await single()
    await assert.rejects(main.opens('apps', 'open', ['notes', { kind: 'other' }, { newWindow: true }]), { status: 409, code: 'not_accepted' } as never)
    await assert.rejects(main.opens('apps', 'open', ['notes', { name: 'x' }, { newWindow: true }]), { status: 400, code: 'untyped_request' } as never)
    await assert.rejects(main.opens('apps', 'open', ['other']), { status: 403 } as never)
    await assert.rejects(main.opens('apps', 'open', [{ kind: 'open-file', path: '/x.txt' }]), { status: 501 } as never)
    await assert.rejects(main.opens('apps', 'open', ['notes', null, { newWindow: true, path: '/a#b' }]), { status: 400 } as never)
    await assert.rejects(main.opens('apps', 'open', ['notes', null, { newWindow: true, parent: 77 }]), { status: 404 } as never)
    await assert.rejects(main.opens('apps', 'open', ['notes', null, { root: 'x' }]), { status: 403 } as never)
    assert.equal(launchers.length, 1)
    session.end(0)
  })

  test('an app that may open another app is told that only a desktop session runs it', async () => {
    const { main, session } = await single(manifest({ multiple: true, capabilities: { open: ['notes', 'mail'] } }))
    await assert.rejects(main.opens('apps', 'open', ['mail']), { status: 501, message: /runs only notes; open mail in a desktop session/ } as never)
    await assert.rejects(main.opens('apps', 'open', [{ kind: 'open-link', url: 'https://example.com/' }]), { status: 403 } as never, 'links by type need openFiles')
    session.end(0)
  })

  test('an app that is not multiple keeps one window: apps.open newWindow raises it, window.open is refused (the page uses its own window)', async () => {
    const { main, launchers, session } = await single(manifest())
    const opened = (await main.opens('apps', 'open', ['notes', null, { newWindow: true }])) as Record<string, unknown>
    assert.deepEqual([opened['running'], launchers.length], [true, 1])
    await assert.rejects(main.opens('window', 'open', ['http://acde.local/second.html']), { status: 409, code: 'not_multiple' } as never)
    session.end(0)
  })

  test('window.open opens a page of the app\'s origin in a new window, keeping query and fragment; the opener closes, focuses and navigates it', async () => {
    const { fake, main, launchers, session } = await single()
    const { window } = (await main.opens('window', 'open', ['http://acde.local/second.html?q=1#part'])) as { window: number }
    const popup = launchers[1]!
    assert.deepEqual([window, popup.session.path, fake.granted[1]], [popup.window, '/second.html?q=1#part', { mode: 'free' }])
    for (const url of ['https://example.com/', 'http://acde.local.evil/x', 'http://acde.local//evil/x', 7])
      await assert.rejects(main.opens('window', 'open', [url]), { status: 400 } as never, String(url))
    assert.equal(await main.opens('window', 'opened', [window, 'focus']), true)
    assert.deepEqual(fake.focused, [window])
    await main.opens('window', 'opened', [window, 'navigate', 'http://acde.local/third.html', true])
    assert.deepEqual(popup.told, [{ type: 'navigate', url: 'http://acde.local/third.html', replace: true }])
    await assert.rejects(main.opens('window', 'opened', [window, 'navigate', 5]), { status: 400 } as never)
    await assert.rejects(main.opens('window', 'opened', [window, 'explode']), { status: 400 } as never)
    await assert.rejects(popup.opens('window', 'opened', [1, 'close']), { status: 404 } as never, 'only the opener controls a window')
    assert.equal(await main.opens('window', 'opened', [window, 'close']), true)
    assert.deepEqual(popup.closes, [false])
    await tick()
    assert.deepEqual(fake.released, [window])
    assert.deepEqual(main.told, [{ type: 'openedclosed', window }])
    await assert.rejects(main.opens('window', 'opened', [window, 'focus']), { status: 404 } as never)
    session.end(0)
  })

  test('a popup the user closes tells its opener; the main window closing ends the session and closes the rest', async () => {
    const { fake, main, launchers, session, running } = await single()
    const { window } = (await main.opens('window', 'open', ['http://acde.local/second.html'])) as { window: number }
    fake.emit({ type: 'windowcloserequest', window })
    assert.deepEqual(launchers[1]!.seen.map((e) => e.type), ['windowcloserequest'])
    launchers[1]!.end(0)
    await tick()
    assert.deepEqual(main.told, [{ type: 'openedclosed', window }])
    await main.opens('window', 'open', ['http://acde.local/second.html'])
    main.end(0)
    assert.equal(await running, 0)
    assert.deepEqual(launchers[2]!.closes, [true])
    void session
  })

  test('links and window.openUrl: http and https go to the system browser; other schemes have no app here', async () => {
    const { fake, main, session } = await single()
    await main.opens('window', 'openUrl', ['https://example.com/a b'])
    await main.opens('apps', 'open', [{ kind: 'open-link', url: 'http://example.com/' }])
    assert.deepEqual(fake.handed, ['https://example.com/a%20b', 'http://example.com/'])
    await assert.rejects(main.opens('window', 'openUrl', ['mailto:a@b.c']), { status: 404, code: 'no_app' } as never)
    await assert.rejects(main.opens('window', 'openUrl', ['nothing']), { status: 400 } as never)
    session.end(0)
  })

  test('host events go to the window they name; dev requests reach every window by its web name, a snapshot the focused one', async () => {
    const { fake, main, launchers, session } = await single()
    const { window } = (await main.opens('window', 'open', ['http://acde.local/second.html'])) as { window: number }
    const popup = launchers[1]!
    fake.emit({ type: 'windowactivate', window })
    fake.emit({ type: 'shortcut', key: 'mod+s' })
    assert.deepEqual([main.seen.map((e) => e.type), popup.seen.map((e) => e.type)], [['shortcut'], ['windowactivate']])
    fake.emit({ type: 'devrequest', key: JSON.stringify({ id: 1, op: 'webs' }) })
    await tick()
    assert.deepEqual((JSON.parse(fake.responses[0]![2]) as { webs: { name: string }[] }).webs.map((w) => w.name), ['notes#1', 'notes#2'])
    fake.emit({ type: 'devrequest', key: JSON.stringify({ id: 2, op: 'eval', web: 'notes#2', code: '1' }) })
    fake.emit({ type: 'devrequest', key: JSON.stringify({ id: 3, op: 'eval', code: '1' }) })
    fake.rows.find((r) => r.window === window)!.focus = true
    fake.emit({ type: 'devrequest', key: JSON.stringify({ id: 4, op: 'snapshot' }) })
    fake.emit({ type: 'devrequest', key: JSON.stringify({ id: 5, op: 'eval', web: 'zzz', code: '1' }) })
    await tick()
    const ids = (seen: ShellEvent[]) => seen.filter((e) => e.type === 'devrequest').map((e) => JSON.parse(String(e['key'])).id)
    assert.deepEqual([ids(main.seen), ids(popup.seen)], [[3], [2, 4]])
    assert.equal(fake.responses.find((r) => r[0] === 5)?.[1], false)
    fake.emit({ type: 'devreload' })
    assert.deepEqual([main.seen.at(-1)?.type, popup.seen.at(-1)?.type], ['devreload', 'devreload'])
    session.end(0)
  })

  test('a popup window remembers where it was when it reopens after a reload', async () => {
    const { fake, main, launchers, session } = await single()
    const { window } = (await main.opens('window', 'open', ['http://acde.local/second.html'])) as { window: number }
    fake.emit({ type: 'windowgone', window, x: 10, y: 20, width: 300, height: 200 })
    assert.deepEqual(launchers[1]!.seat.grant!(), { mode: 'free', rect: [10, 20, 300, 200] })
    assert.deepEqual(main.seen, [])
    session.end(0)
  })
})
