import assert from 'node:assert/strict'
import { describe, test } from 'node:test'
import { SHELL_MODULES } from '@acde/api/manifest'
import { bindNatives } from '../../page/src/sys/natives.ts'
import type { ShellEvent } from '../src/app/events.ts'
import type { Session, Welcome } from '../src/manager/manager.ts'
import type { Grant, GrantOptions, LauncherShell } from '../src/shell.ts'
import { ShellHub } from '../src/local/hub.ts'
import type { LocalLink } from '../src/local/link.ts'
import { LocalRegistry, type LocalFiles } from '../src/local/registry.ts'
import { LocalSession, type Seat, type SeatedLauncher, type ServiceRunner } from '../src/local/session.ts'
import { LocalOpener } from '../src/local/open.ts'

const env = { HOME: '/home/dev', XDG_STATE_HOME: '/state', ACDE_STORAGE: '/storage', ACDE_PLACES: '/docs' }
const made: string[] = []
bindNatives({
  host: { logEnabled: () => false, log: () => {} },
  sys: {
    platform: 'darwin', argv: [], pid: 4242, env: () => env, stderr: () => {}, homedir: () => '/home/dev', mkdir: (path: string) => void made.push(path), chmod: () => {},
    realpath: (path: string) => path.replace(/\/link$/, '/real'),
    languages: () => [],
    stat: (path: string) => {
      if (path === '/work/desk/dist/wall') return { isFile: false, isDirectory: true, isSymbolicLink: false, size: 0, mtimeMs: 1, mode: 0o755 }
      if (path === '/work/desk/dist/wall/index.html') return { isFile: true, isDirectory: false, isSymbolicLink: false, size: 1, mtimeMs: 1, mode: 0o644 }
      return null
    },
    lendPaths: (app: string, paths: readonly string[]) => paths.map((path) => ({ name: `${app}:${path}`, label: path.split('/').at(-1)!, kind: path.startsWith('/dirs/') ? 'directory' : 'file', writable: true })),
  },
} as never)

const app = (id: string, extra: object = {}) => ({ id, label: id.toUpperCase(), icon: 'apps', entry: '/index.html', ...extra })
const dev = (path: string[]) => ({ dev: path, system: [], user: null })
const pkg = (name: string, acde: object) => JSON.stringify({ name, acde: { apiLevel: 1, ...acde } })

function files(given: Record<string, string>, extra: readonly string[] = []): LocalFiles {
  return {
    readText: (path) => given[path] ?? null,
    readDir: (dir) => [...new Set(Object.keys(given).filter((p) => p.startsWith(`${dir}/`)).map((p) => p.slice(dir.length + 1).split('/')[0]!))],
    isFile: (path) => path in given || extra.includes(path),
  }
}

const DESK = pkg('desk', {
  desktops: [{ id: 'desk', name: 'Desk', entry: 'index.html', services: ['clock', { name: 'notes', modules: ['windows'] }, 'missing'] }],
  services: [{ name: 'clock', module: 'services/clock.js' }, { name: 'notes', module: 'services/notes.js' }],
  apps: [app('settings', { capabilities: { windows: true, network: true, terminal: true } })],
})

const TREE = {
  '/work/desk/package.json': DESK,
  '/work/appa/package.json': pkg('appa', { apps: [app('appa', { requests: ['greet'], services: ['clock'], icon: '/img/a.svg', mimeTypes: ['text/markdown', 'image/*'], capabilities: { fs: { roots: ['documents'] } } })], assets: { '/img/': ['art'] } }),
  '/work/appb/package.json': pkg('appb', { apps: [app('appb', { capabilities: { open: ['appa', 'appb'], terminal: true, windows: true, fs: { roots: ['documents', 'nowhere'] } } }), app('appa')] }),
}

describe('the local registry of acdev dev', () => {
  test('the desktop\'s package is the system one; apps from every package in ACDE_PATH; a second app with the same id is refused', () => {
    const registry = LocalRegistry.scan(files(TREE, ['/work/appa/art/a.svg']), dev(['/work']), 'desk')
    assert.equal(registry.desktop.desktop.id, 'desk')
    assert.deepEqual(new Map(registry.apps.map((a) => [a.app.id, a.package.system])), new Map([['appa', false], ['appb', false], ['settings', true]]))
    assert.ok(registry.refused.some((line) => line.includes('app appa is already in /work/appa')))
    assert.ok(registry.refused.some((line) => line.includes('lists service missing')))
    assert.deepEqual(registry.desktop.services.map((s) => [s.grant.name, s.grant.modules, s.module]), [
      ['clock', [], '/work/desk/services/clock.js'],
      ['notes', ['windows'], '/work/desk/services/notes.js'],
    ])
  })

  test('an icon file of a package is listed under /acde-packages/<root>/, which the desktop gets as a resource', () => {
    const registry = LocalRegistry.scan(files(TREE, ['/work/appa/art/a.svg']), dev(['/work']), 'desk')
    const listed = registry.listed().find((a) => a.id === 'appa')!
    assert.equal(listed.icon, '/acde-packages/dev-0/appa/art/a.svg')
    assert.deepEqual(registry.packageResources(), [{ prefix: '/acde-packages/dev-0/', dirs: ['/work/'] }])
  })

  test('roots as acdes names them: ACDE_PATH, then XDG_DATA_DIRS/acde/packages, then the user\'s; only the desktop\'s package is a system one', () => {
    const tree = {
      '/usr/share/acde/packages/dopame/package.json': pkg('dopame', { desktops: [{ id: 'dopame', name: 'Dopame', entry: 'i.html' }], apps: [app('files')] }),
      '/home/dev/.local/share/acde/packages/notes/package.json': pkg('notes', { apps: [app('notes')] }),
      '/usr/share/acde/packages/store/package.json': pkg('store', { apps: [app('store')] }),
      '/work/appa/package.json': TREE['/work/appa/package.json'],
    }
    const registry = LocalRegistry.scan(files(tree), { dev: ['/work/appa'], system: ['/usr/local/share', '/usr/share'], user: '/home/dev/.local/share' }, 'dopame')
    assert.deepEqual(registry.roots.map((r) => [r.name, r.dir]), [
      ['dev-0', '/work/appa'], ['system-0', '/usr/local/share/acde/packages'], ['system-1', '/usr/share/acde/packages'], ['user', '/home/dev/.local/share/acde/packages'],
    ])
    assert.deepEqual(registry.apps.map((a) => [a.app.id, a.package.system]), [['appa', false], ['files', true], ['store', false], ['notes', false]])
  })

  test('the desktop\'s icon is its package file when the manifest names one that is there', () => {
    const iconed = (icon: unknown) => ({
      '/work/desk/package.json': pkg('desk', { desktops: [{ id: 'desk', name: 'Desk', entry: 'index.html', icon }] }),
    })
    assert.equal(LocalRegistry.scan(files(iconed('art/desk.svg'), ['/work/desk/art/desk.svg']), dev(['/work']), 'desk').desktopIcon(), '/work/desk/art/desk.svg')
    assert.equal(LocalRegistry.scan(files(iconed('art/desk.svg')), dev(['/work']), 'desk').desktopIcon(), null, 'not there')
    assert.equal(LocalRegistry.scan(files(iconed('../desk.svg'), ['/work/desk.svg']), dev(['/work']), 'desk').desktopIcon(), null, 'outside the package')
    assert.equal(LocalRegistry.scan(files(iconed('preferences-desktop'), ['/work/desk/preferences-desktop']), dev(['/work']), 'desk').desktopIcon(), null)
    assert.equal(LocalRegistry.scan(files(TREE), dev(['/work']), 'desk').desktopIcon(), null, 'none given')
  })

  test('a package outside the contract levels is refused: its apps are not listed; its desktop does not start', () => {
    const tree = { ...TREE, '/work/old/package.json': JSON.stringify({ name: 'old', acde: { apps: [app('olda')] } }) }
    const registry = LocalRegistry.scan(files(tree), dev(['/work']), 'desk')
    assert.equal(registry.app('olda'), undefined)
    assert.ok(registry.refused.some((line) => line.startsWith('/work/old/package.json: no acde.apiLevel')), registry.refused.join('\n'))
    const above = { '/work/desk/package.json': JSON.stringify({ name: 'desk', acde: { ...JSON.parse(DESK).acde, apiLevel: 99 } }) }
    assert.throws(() => LocalRegistry.scan(files(above), dev(['/work']), 'desk'), { message: /^desktop desk: needs level 99, runtime/, status: 409 } as never)
  })

  test('no desktop id takes the first desktop; an unknown one is a 404', () => {
    assert.equal(LocalRegistry.scan(files(TREE), dev(['/work']), null).desktop.desktop.id, 'desk')
    assert.throws(() => LocalRegistry.scan(files(TREE), dev(['/work']), 'other'), {
      message: 'no desktop other in ACDE_PATH or the package folders (/work): give acdev dev a desktop project (--desktop <folder>; '
        + 'acdev new <name> --template desktop makes one), or install a desktop package (acdev install in its project)',
      status: 404,
    } as never)
  })

  test('an explicit package directory selects its own desktop and keeps apps from the search roots', () => {
    const directory = '/projects/桌面 with spaces'
    const tree = { ...TREE, [`${directory}/package.json`]: DESK }
    const registry = LocalRegistry.scan(files(tree), dev(['/work']), { directory })
    assert.equal(registry.desktop.package.dir, directory)
    assert.equal(registry.app('settings')?.package.dir, directory)
    assert.equal(registry.app('appa')?.package.dir, '/work/appa')
    assert.deepEqual(registry.packageResources().map((resource) => resource.dirs[0]), [`${directory}/`, '/work/'])

    assert.throws(() => LocalRegistry.scan(files(tree), dev(['/work']), { directory: '/projects' }), {
      message: '/projects: no acde desktop in its package.json',
      status: 404,
    } as never)
  })
})

class FakeShell {
  readonly events: ShellEvent[] = []
  readonly responses: [number, boolean, string][] = []
  readonly released: number[] = []
  readonly focused: number[] = []
  readonly granted: GrantOptions[] = []
  #wake: (() => void) | null = null
  #next = 1 << 20
  rows: { id: number; window: number; focus: boolean }[] = []

  get shell(): LauncherShell {
    return {
      pump: () => this.events.splice(0),
      onEvents: (callback: () => void) => {
        this.#wake = callback
      },
      grant: (options: GrantOptions): Grant => {
        this.granted.push(options)
        const window = options.desktop ? 1 : this.#next++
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
      screenshot: () => Promise.resolve({ width: 10, height: 10 }),
      close: () => {},
      outputs: () => ['host'],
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
  #end: ((code: number) => void) | null = null
  readonly ended: Promise<number>

  constructor(readonly session: Session, readonly link: LocalLink, readonly seat: Seat) {
    this.ended = new Promise((resolve) => {
      this.#end = resolve
    })
    seat.shell.onEvents(() => this.seen.push(...seat.shell.pump()))
  }

  start(): void {
    this.window = this.seat.shell.grant(this.seat.grant?.() ?? { desktop: true }).window
  }

  run(): Promise<number> {
    return this.ended
  }

  end(code = 0): void {
    this.#end?.(code)
  }

  readonly closes: boolean[] = []

  close(force = false): Promise<boolean> {
    this.closes.push(force)
    this.end(0)
    return Promise.resolve(true)
  }

  devAnswer(request: Record<string, unknown>): Promise<unknown> {
    if (request['op'] !== 'webs') return Promise.resolve({ op: request['op'] })
    const name = this.session.kind === 'desktop' ? 'desktop' : `${this.session.found!.app.id}#${this.session.instance}`
    return Promise.resolve({ webs: [{ name, app: this.session.found?.app.id ?? null, kind: this.session.kind, window: this.window, title: this.session.label }] })
  }

  page() {
    return { window: this.window, rpc: null, record: { kind: 'web' as const, app: this.session.found?.app.id ?? null, title: this.session.label } }
  }

  readonly told: Record<string, unknown>[] = []

  tell(event: Record<string, unknown> & { type: string }): void {
    this.told.push(event)
  }

  readonly delivered: (Record<string, unknown> | null)[] = []

  deliver(request: Record<string, unknown> | null): void {
    this.delivered.push(request)
  }
}

class FakeService implements ServiceRunner {
  readonly events: ShellEvent[] = []
  constructor(readonly link: LocalLink, readonly welcome: Welcome, readonly provides: Record<string, unknown>, readonly generation: number) {}

  take(): ShellEvent[] {
    return this.events.splice(0)
  }

  start(): Promise<void> {
    this.link.send({ ready: { provides: this.provides } })
    return Promise.resolve()
  }

  run(): Promise<number> {
    return new Promise((resolve) => {
      this.link.onEvents(() => {
        for (const event of this.link.pump()) {
          this.events.push(event as ShellEvent)
          if (event.type === 'managerclosed') resolve(0)
        }
      })
    })
  }
}

const shape = (methods: string[]) => ({ methods, values: {}, sync: {}, callable: false })
const tick = () => new Promise((resolve) => setTimeout(resolve, 0))

function session(tree: Record<string, string> = TREE, extra: Partial<ConstructorParameters<typeof LocalSession>[0]> = {}) {
  const fake = new FakeShell()
  const published: string[][] = []
  const devtools = { open: () => ({ port: 9222 }), targets: (list: { title: string }[]) => void published.push(list.map((t) => t.title)) }
  const launchers: FakeLauncher[] = []
  const services: FakeService[] = []
  const registry = () => LocalRegistry.scan(files(tree), dev(['/work']), 'desk')
  const written: Record<string, string> = {}
  const openFiles = {
    readText: (path: string) => written[path] ?? null,
    readDir: () => [],
    isDirectory: (path: string) => path === '/docs' || /^\/dirs\/[^./]+$/.test(path),
    exists: () => true,
    writeText: (path: string, text: string) => {
      written[path] = text
    },
  }
  const opener = new LocalOpener(openFiles, { data: [], config: '/cfg', configDirs: [], applications: [] })
  const handedToSystem: string[] = []
  const local = new LocalSession({
    shell: fake.shell,
    env,
    devtools,
    opener,
    openDefault: async (path) => void handedToSystem.push(path),
    registry: registry(),
    rescan: registry,
    launcher: (given, link, seat) => {
      const launcher = new FakeLauncher(given, link, seat)
      launchers.push(launcher)
      return launcher
    },
    service: (link, welcome, generation) => {
      const service = new FakeService(link, welcome, welcome.name === 'desk.clock' ? { clock: shape(['now', 'watch']), apps: shape(['x']) } : {}, generation)
      services.push(service)
      return service
    },
    ...extra,
  })
  const running = local.run()
  return { fake, launchers, services, local, running, published, handedToSystem }
}

async function started(tree?: Record<string, string>, extra?: Partial<ConstructorParameters<typeof LocalSession>[0]>) {
  const s = session(tree, extra)
  for (let i = 0; i < 20 && s.launchers.length === 0; i++) await tick()
  const desktop = s.launchers[0]!
  return { ...s, desktop }
}

describe('the local session of acdev dev: a desktop and its apps in one host window', () => {
  test('services start first; the desktop gets every shell module, the services that are ready, and the package roots', async () => {
    const { desktop, local, services } = await started()
    const named = services.map((s) => [s.welcome.kind, s.welcome.name, s.welcome.modules])
    assert.deepEqual(named, [['service', 'desk.clock', []], ['service', 'desk.notes', ['windows']]], 'a service is named desktop.service')
    const welcome = desktop.link.welcome
    assert.deepEqual([welcome.kind, welcome.level, welcome.tier.shell], ['desktop', 'desktop', [...SHELL_MODULES]])
    assert.deepEqual(Object.keys(welcome.services ?? {}), ['clock'])
    assert.ok(welcome.resources.some((r) => r.prefix === '/acde-packages/dev-0/'))
    assert.deepEqual((welcome.grants as unknown as { fs: unknown }).fs, { places: ['desktop', 'documents', 'downloads', 'music', 'pictures', 'videos'], paths: false })
    assert.equal(desktop.window, 1)
    local.end(0)
  })

  test('apps.open starts the app in a free window, tells the desktop, and a second open raises it and hands over the request', async () => {
    const { desktop, launchers, fake, local } = await started()
    const opened = (await desktop.link.call('apps', 'open', ['appa'])) as Record<string, unknown>
    const appa = launchers[1]!
    assert.deepEqual([opened['app'], opened['instance'], opened['window'], opened['pid']], ['appa', 1, appa.window, 4242])
    assert.deepEqual(appa.seat.grant!(), { mode: 'free' })
    assert.deepEqual([appa.link.welcome.kind, appa.link.welcome.level, appa.link.welcome.tier.shell], ['app', 'third-party', []])
    const told = desktop.link.pump()
    assert.ok(told.some((e) => e.type === 'windowopen' && e['window'] === appa.window && e['appId'] === 'appa' && e['web'] === 'appa#1'))
    const again = (await desktop.link.call('apps', 'open', ['appa', { kind: 'greet', name: 'hi' }])) as Record<string, unknown>
    assert.equal(again['running'], true)
    assert.equal(launchers.length, 2)
    assert.deepEqual(appa.link.pump().filter((e) => e.type === 'request').map((e) => e['request']), [{ kind: 'greet', name: 'hi' }])
    assert.deepEqual(fake.focused, [appa.window])
    local.end(0)
  })

  test('a request needs a kind the app accepts; apps open others only as their capabilities.open allows', async () => {
    const { desktop, launchers, local } = await started()
    await assert.rejects(desktop.link.call('apps', 'open', ['appa', { name: 'x' }]), { status: 400, code: 'untyped_request' } as never)
    await assert.rejects(desktop.link.call('apps', 'open', ['appa', { kind: 'other' }]), { status: 409, code: 'not_accepted' } as never)
    await assert.rejects(desktop.link.call('apps', 'open', ['nope']), { status: 404 } as never)
    await desktop.link.call('apps', 'open', ['appb'])
    const appb = launchers[1]!
    await appb.link.call('apps', 'open', ['appa'])
    await assert.rejects(appb.link.call('apps', 'open', ['settings']), { status: 403 } as never)
    local.end(0)
  })

  test('apps.open options: size for the new window, and a parent (with modal) of the caller\'s own app', async () => {
    const { desktop, launchers, local } = await started()
    await desktop.link.call('apps', 'open', ['appb', null, { size: [420, 300] }])
    const appb = launchers[1]!
    assert.deepEqual(appb.seat.grant!(), { mode: 'free', size: [420, 300] })
    await assert.rejects(appb.link.call('apps', 'open', ['appa', null, { parent: desktop.window }]), { status: 403 } as never)
    await assert.rejects(appb.link.call('apps', 'open', ['appa', null, { size: [0, 10] }]), { status: 400 } as never)
    await desktop.link.call('apps', 'open', ['appa', null, { parent: appb.window, modal: true, hidden: true }])
    const appa = launchers[2]!
    assert.deepEqual(appa.seat.grant!(), { mode: 'free', parent: appb.window, modal: true, hidden: true })
    await assert.rejects(desktop.link.call('apps', 'open', ['appa', null, { hidden: 'no' }]), { status: 400 } as never)
    await assert.rejects(appb.link.call('apps', 'open', ['appa', null, { hidden: true }]), { status: 403 } as never)
    await appb.link.call('apps', 'open', ['appa', null, { hidden: false }])
    await appb.link.call('apps', 'open', ['appb', null, { hidden: true }])
    local.end(0)
  })

  test('apps.open option path: an app opens a new window of its own at one of its pages; nobody else, nothing outside its origin', async () => {
    const multi = { ...TREE, '/work/appc/package.json': pkg('appc', { apps: [app('appc', { multiple: true, capabilities: { open: ['appc', 'appa'] } }), app('srv', { entry: '/srv/', backend: { entry: '/app/srv/backend/server.js' }, multiple: true, capabilities: { open: ['srv'] } })] }) }
    const { desktop, launchers, local } = await started(multi)
    await desktop.link.call('apps', 'open', ['appc'])
    const appc = launchers[1]!
    assert.equal(appc.session.path, null, 'a window opens at its entry unless asked')
    await appc.link.call('apps', 'open', ['appc', null, { newWindow: true, path: '/__start.html?bw=2' }])
    assert.equal(launchers[2]!.session.path, '/__start.html?bw=2')
    assert.equal(launchers[2]!.link.welcome.path, '/__start.html?bw=2')
    await assert.rejects(desktop.link.call('apps', 'open', ['appc', null, { newWindow: true, path: '/x.html' }]), { status: 403 } as never)
    await assert.rejects(appc.link.call('apps', 'open', ['appa', null, { path: '/x.html' }]), { status: 403 } as never)
    for (const path of ['x.html', '//evil.example/x.html', '/a#b', '/\\evil', 7])
      await assert.rejects(appc.link.call('apps', 'open', ['appc', null, { newWindow: true, path }]), { status: 400 } as never, String(path))
    await desktop.link.call('apps', 'open', ['srv'])
    const srv = launchers.at(-1)!
    await srv.link.call('apps', 'open', ['srv', null, { newWindow: true, path: '/?bw=4' }])
    assert.equal(launchers.at(-1)!.session.path, '/?bw=4', 'a server-rendered app asks its backend for that page')
    local.end(0)
  })

  test('window.open: a multiple app opens a page of its origin in a new window that only its opener controls (#50)', async () => {
    const multi = { ...TREE, '/work/appc/package.json': pkg('appc', { apps: [app('appc', { multiple: true, capabilities: { open: ['appc'] } })] }) }
    const { desktop, launchers, fake, local } = await started(multi)
    await desktop.link.call('apps', 'open', ['appc'])
    const appc = launchers[1]!
    const { window } = (await appc.link.call('window', 'open', ['http://acde.local/second.html?q=1#part'])) as { window: number }
    const popup = launchers[2]!
    assert.deepEqual([popup.window, popup.session.path, popup.seat.grant!()], [window, '/second.html?q=1#part', { mode: 'free' }])
    assert.ok(desktop.link.pump().some((e) => e.type === 'windowopen' && e['window'] === window && e['web'] === 'appc#2'))
    await assert.rejects(appc.link.call('window', 'open', ['https://example.com/']), { status: 400 } as never)
    await assert.rejects(desktop.link.call('window', 'open', ['http://acde.local/x.html']), { status: 403 } as never)
    await desktop.link.call('apps', 'open', ['appa'])
    await assert.rejects(launchers[3]!.link.call('window', 'open', ['http://acde.local/x.html']), { status: 409, code: 'not_multiple' } as never)
    await assert.rejects(launchers[3]!.link.call('window', 'opened', [window, 'focus']), { status: 404 } as never)
    await appc.link.call('window', 'opened', [window, 'focus'])
    assert.deepEqual(fake.focused, [window])
    await appc.link.call('window', 'opened', [window, 'navigate', 'http://acde.local/third.html', false])
    assert.deepEqual(popup.told, [{ type: 'navigate', url: 'http://acde.local/third.html', replace: false }])
    await appc.link.call('window', 'opened', [window, 'close'])
    assert.deepEqual(popup.closes, [false])
    await tick()
    assert.deepEqual(appc.told, [{ type: 'openedclosed', window }])
    local.end(0)
  })

  test('the desktop closing an app window asks the app first (beforeclose); killing it does not', async () => {
    const { desktop, launchers, local } = await started()
    await desktop.link.call('apps', 'open', ['appa'])
    await desktop.link.call('apps', 'open', ['appb'])
    const [appa, appb] = [launchers[1]!, launchers[2]!]
    desktop.seat.shell.close(appa.window)
    desktop.seat.shell.kill!(appb.window)
    assert.deepEqual([appa.closes, appb.closes], [[false], [true]])
    local.end(0)
  })

  test('the system apps of the desktop\'s package get the shell modules they declare', async () => {
    const { desktop, launchers, local } = await started()
    await desktop.link.call('apps', 'open', ['settings'])
    const welcome = launchers[1]!.link.welcome
    assert.deepEqual([welcome.level, welcome.tier.shell], ['system', ['windows']])
    local.end(0)
  })

  test('when an app ends its window is released and the desktop hears windowclose; the next start is instance 2', async () => {
    const { desktop, launchers, fake, local } = await started()
    await desktop.link.call('apps', 'open', ['appa'])
    const appa = launchers[1]!
    desktop.link.pump()
    appa.end(0)
    await tick()
    assert.deepEqual(fake.released, [appa.window])
    assert.ok(desktop.link.pump().some((e) => e.type === 'windowclose' && e['window'] === appa.window))
    const next = (await desktop.link.call('apps', 'open', ['appa'])) as Record<string, unknown>
    assert.equal(next['instance'], 2)
    local.end(0)
  })

  test('window titles and menus of apps reach the desktop as windowtitle and windowmenus', async () => {
    const { desktop, launchers, local } = await started()
    await desktop.link.call('apps', 'open', ['appa'])
    const appa = launchers[1]!
    desktop.link.pump()
    await appa.link.call('window', 'setTitle', ['Draft'])
    await appa.link.call('window', 'setMenus', [[{ id: 'file', label: 'File', items: [] }]])
    const told = desktop.link.pump()
    assert.deepEqual(told.map((e) => e.type), ['windowtitle', 'windowmenus'])
    assert.equal(told[0]!['title'], 'Draft')
    await desktop.link.call('windows', 'invokeMenu', [{ window: appa.window }, 'file', 'open'])
    assert.deepEqual(appa.link.pump().filter((e) => e.type === 'menuinvoke').map((e) => [e['menu'], e['item'], e['user']]), [['file', 'open', true]])
    local.end(0)
  })
})

describe('what an app may do in the local session (as acdes checks it)', () => {
  test('a third-party app gets no privileged grant it declares and no file paths; a system app of the desktop gets what it declares', async () => {
    const { desktop, launchers, local } = await started()
    await desktop.link.call('apps', 'open', ['appb'])
    await desktop.link.call('apps', 'open', ['settings'])
    const grants = (i: number) => launchers[i]!.link.welcome.grants as unknown as Record<string, unknown>
    assert.deepEqual([grants(1)['terminal'], grants(1)['fs']], [false, { places: ['documents'], paths: false }])
    assert.deepEqual([grants(2)['terminal'], grants(2)['network'], grants(2)['fs']], [true, true, null])
    local.end(0)
  })

  test('shell modules are for the desktop and the system apps that declare them', async () => {
    const { desktop, launchers, local } = await started()
    await desktop.link.call('apps', 'open', ['appb'])
    const appb = launchers[1]!
    await assert.rejects(appb.link.call('windows', 'screenshot', [{ path: '/tmp/x.png' }]), { status: 403, message: /is not a system app/ } as never)
    await assert.rejects(appb.link.call('session', 'logout', []), { status: 403 } as never)
    await assert.rejects(appb.link.call('permissions', 'list', []), { status: 403 } as never)
    await assert.rejects(appb.link.call('apps', 'openPath', ['/x']), { status: 403, message: /openFiles/ } as never)
    await assert.rejects(appb.link.call('capabilities', 'request', ['camera']), { status: 403 } as never)
    await desktop.link.call('apps', 'open', ['settings'])
    assert.deepEqual(await launchers[2]!.link.call('windows', 'screenshot', [{ path: '/tmp/x.png' }]), { path: '/tmp/x.png', width: 10, height: 10 })
    await assert.rejects(launchers[2]!.link.call('session', 'logout', []), { status: 403, message: /declare "session"/ } as never)
    local.end(0)
  })

  test('an app names only the apps its capabilities.open lists, also with a link; opening by type needs openFiles', async () => {
    const { desktop, launchers, local } = await started()
    await desktop.link.call('apps', 'open', ['appb'])
    const appb = launchers[1]!
    await assert.rejects(appb.link.call('apps', 'open', ['settings', { kind: 'open-link', url: 'https://a.b' }]), { status: 403 } as never)
    await assert.rejects(appb.link.call('apps', 'open', [{ kind: 'open-link', url: 'https://a.b' }]), { status: 403, message: /openFiles/ } as never)
    local.end(0)
  })
})

describe('opening files in the local session (as acdes defaults.rs)', () => {
  test('openPath starts the app whose manifest lists the type, with an open-file request', async () => {
    const { desktop, launchers, local } = await started()
    const opened = (await desktop.link.call('apps', 'openPath', ['/docs/a.md'])) as Record<string, unknown>
    assert.equal(opened['app'], 'appa')
    assert.deepEqual(launchers[1]!.link.welcome.request, {
      kind: 'open-file', file: 'a.md', entry: { name: 'appa:/docs/a.md', label: 'a.md', kind: 'file', writable: true },
    })
    await desktop.link.call('apps', 'openPath', ['/docs/b.png'])
    assert.deepEqual(launchers[1]!.link.pump().filter((e) => e.type === 'request').map((e) => (e['request'] as { file: string }).file), ['b.png'])
    local.end(0)
  })

  test('nobody opens it: the desktop hands it to the system default; an app gets 404 no_app; an app names a program only if it is a system app', async () => {
    const { desktop, launchers, local, handedToSystem } = await started()
    assert.deepEqual(await desktop.link.call('apps', 'openPath', ['/docs/a.pdf']), { kind: 'native', id: null, window: 0, pid: 0 })
    assert.deepEqual(handedToSystem, ['/docs/a.pdf'])
    await desktop.link.call('apps', 'open', ['appb'])
    const appb = launchers[1]!
    await assert.rejects(appb.link.call('apps', 'openPath', ['/docs/a.pdf']), { status: 403, message: /openFiles/ } as never)
    await desktop.link.call('apps', 'open', ['settings'])
    await assert.rejects(launchers[2]!.link.call('apps', 'openPath', ['/docs/a.pdf']), { status: 403 } as never)
    await assert.rejects(desktop.link.call('apps', 'openPath', ['relative.md']), { status: 400 } as never)
    await assert.rejects(desktop.link.call('apps', 'openPath', ['/docs/a.md', { app: 'gedit.desktop' }]), { status: 404 } as never)
    local.end(0)
  })

  test('a link nobody in the packages opens goes to the system default (http and https only); otherwise 404 no_app; an app that lists the scheme wins', async () => {
    const web = pkg('web', { apps: [app('web', { schemes: ['https'] })] })
    const { desktop, launchers, local, handedToSystem, fake } = await started()
    assert.deepEqual(await desktop.link.call('apps', 'open', [{ kind: 'open-link', url: 'https://example.com/a?b=c' }]), { kind: 'native', id: null, window: 0, pid: 0 })
    await desktop.link.call('apps', 'open', ['appb'])
    assert.deepEqual(await launchers[1]!.link.call('window', 'openUrl', ['http://example.com/']), { kind: 'native', id: null, window: 0, pid: 0 })
    await desktop.link.call('apps', 'open', [{ kind: 'open-link', url: 'HTTPS://Example.COM' }])
    assert.deepEqual(handedToSystem, ['https://example.com/a?b=c', 'http://example.com/', 'https://example.com/'])
    await assert.rejects(desktop.link.call('apps', 'open', [{ kind: 'open-link', url: 'mailto:a@b.c' }]), { status: 404, code: 'no_app' } as never)
    await assert.rejects(desktop.link.call('apps', 'open', ['nobody', { kind: 'open-link', url: 'https://example.com/' }]), { status: 404, message: /no app nobody/ } as never)
    fake.emit({ type: 'devrequest', key: JSON.stringify({ id: 7, op: 'open', url: 'https://example.com/dev' }) })
    for (let i = 0; i < 20 && !fake.responses.some((r) => r[0] === 7); i++) await tick()
    assert.match(fake.responses.find((r) => r[0] === 7)![2], /opened https:\/\/example.com\/dev with the system/)
    assert.equal(handedToSystem.length, 4)
    local.end(0)

    const own = await started({ ...TREE, '/work/web/package.json': web })
    const opened = (await own.desktop.link.call('apps', 'open', [{ kind: 'open-link', url: 'https://example.com/' }])) as Record<string, unknown>
    assert.equal(opened['app'], 'web')
    assert.deepEqual(own.launchers[1]!.link.welcome.request, { kind: 'open-link', url: 'https://example.com/' })
    assert.deepEqual(own.handedToSystem, [])
    own.local.end(0)

    const bare = await started(TREE, { openDefault: undefined })
    await assert.rejects(bare.desktop.link.call('apps', 'open', [{ kind: 'open-link', url: 'https://example.com/' }]), { status: 404, code: 'no_app' } as never)
    bare.local.end(0)
  })

  test('a program the system lists for the scheme opens links only for the desktop and system apps; other apps fall back to the system default', async () => {
    const browser = '[Desktop Entry]\nType=Application\nName=Firefox\nMimeType=text/html;x-scheme-handler/https;\n'
    const opener = new LocalOpener({
      readText: (path) => (path === '/apps/firefox.desktop' ? browser : null),
      readDir: (dir) => (dir === '/apps' ? ['firefox.desktop'] : []),
      isDirectory: () => false,
      exists: () => true,
      writeText: () => undefined,
    }, { data: [], config: '/cfg', configDirs: [], applications: ['/apps'] })
    const { desktop, launchers, local, handedToSystem } = await started(TREE, { opener })
    await assert.rejects(desktop.link.call('apps', 'open', [{ kind: 'open-link', url: 'https://example.com/' }]), { status: 501, message: /open-link with a program/ } as never)
    await desktop.link.call('apps', 'open', ['appb'])
    assert.deepEqual(await launchers[1]!.link.call('window', 'openUrl', ['https://example.com/']), { kind: 'native', id: null, window: 0, pid: 0 })
    assert.deepEqual(handedToSystem, ['https://example.com/'])
    local.end(0)
  })

  test('pages hand over only paths they can reach on the host: the dev places and folders lent to them; the dev channel is not limited', async () => {
    const { desktop, launchers, fake, local } = await started()
    await assert.rejects(desktop.link.call('apps', 'openPath', ['/etc/passwd.md']), { status: 403, message: /outside what this session gives pages/ } as never)
    await desktop.link.call('apps', 'open', ['appa', null, { root: '/dirs/usb' }])
    await assert.rejects(launchers[1]!.link.call('apps', 'openPath', ['/dirs/usb/a.md']), { status: 403, message: /openFiles/ } as never)
    await desktop.link.call('apps', 'open', ['appb'])
    await assert.rejects(launchers[2]!.link.call('apps', 'open', ['appa', { kind: 'open-file', path: '/docs/a.md' }]), { status: 403, message: /openFiles/ } as never)
    fake.emit({ type: 'devrequest', key: JSON.stringify({ id: 9, op: 'open', path: '/elsewhere/n.md' }) })
    for (let i = 0; i < 20 && !fake.responses.some((r) => r[0] === 9); i++) await tick()
    assert.match(fake.responses.find((r) => r[0] === 9)![2], /opened \/elsewhere\/n.md with appa/)
    local.end(0)
  })

  test('the desktop lends a folder: the app gets it as a root with the request, also when running; unlend takes it back', async () => {
    const { desktop, launchers, local } = await started()
    await desktop.link.call('apps', 'open', ['appa', { kind: 'greet' }, { root: { dir: '/dirs/usb', label: 'USB' } }])
    const appa = launchers[1]!
    assert.deepEqual(appa.link.welcome.request, { kind: 'greet', root: 'appa:/dirs/usb' })
    assert.deepEqual(appa.link.pump().filter((e) => e.type === 'lend').map((e) => e['name']), ['appa:/dirs/usb'])
    await desktop.link.call('apps', 'open', ['appa', { kind: 'greet' }, { root: '/dirs/other' }])
    assert.deepEqual(appa.link.pump().map((e) => [e.type, e['name'] ?? (e['request'] as { root?: string })?.root]), [['lend', 'appa:/dirs/other'], ['request', 'appa:/dirs/other']])
    assert.deepEqual(await desktop.link.call('apps', 'unlend', ['/dirs/usb']), { revoked: 1 })
    assert.deepEqual(appa.link.pump().map((e) => [e.type, e['name']]), [['unlend', 'appa:/dirs/usb']])
    await desktop.link.call('apps', 'open', ['appb'])
    await assert.rejects(launchers[2]!.link.call('apps', 'open', ['appa', null, { root: '/dirs/x' }]), { status: 403 } as never)
    await assert.rejects(desktop.link.call('apps', 'open', ['settings', null, { root: '/dirs/x' }]), { status: 409 } as never)
    local.end(0)
  })

  test('an open-file request by type, handlers and setDefault', async () => {
    const { desktop, launchers, local } = await started()
    await desktop.link.call('apps', 'open', [{ kind: 'open-file', path: '/docs/c.md' }])
    assert.equal((launchers[1]!.link.welcome.request as { file: string }).file, 'c.md')
    const listed = (await desktop.link.call('apps', 'handlers', ['/docs/c.md'])) as { mime: string; handlers: { id: string; default: boolean }[] }
    assert.deepEqual([listed.mime, listed.handlers.map((h) => [h.id, h.default])], ['text/markdown', [['appa', true]]])
    assert.equal(await desktop.link.call('apps', 'setDefault', ['text/markdown', 'appa']), 'appa')
    await assert.rejects(desktop.link.call('apps', 'setDefault', ['text/markdown', 'nope']), { status: 404 } as never)
    await assert.rejects(desktop.link.call('apps', 'setDefault', ['markdown', 'appa']), { status: 400 } as never)
    local.end(0)
  })
})

describe('files the system opens with the host app (Finder, the Dock)', () => {
  const tree = {
    ...TREE,
    '/work/finder/package.json': pkg('finder', { apps: [app('finder', { mimeTypes: ['inode/directory'], capabilities: { fs: { roots: ['documents'] } } })] }),
  }
  const settle = async () => {
    for (let i = 0; i < 10; i++) await tick()
  }

  test('they wait until the desktop is on screen, then each opens with its app, lent to that app alone', async () => {
    const { desktop, launchers, fake, local } = await started(tree)
    fake.emit({ type: 'hostopen', files: ['/elsewhere/n.md', 'relative.md', 7] })
    await settle()
    assert.equal(launchers.length, 1)
    await desktop.link.call('page', 'shown', [])
    await settle()
    const appa = launchers[1]!
    assert.deepEqual(appa.link.welcome.request, {
      kind: 'open-file', file: 'n.md', entry: { name: 'appa:/elsewhere/n.md', label: 'n.md', kind: 'file', writable: true },
    })
    await desktop.link.call('page', 'shown', [])
    fake.emit({ type: 'hostopen', files: ['/elsewhere/m.md'] })
    await settle()
    assert.equal(launchers.length, 2)
    assert.deepEqual(appa.link.pump().filter((e) => e.type === 'request').map((e) => (e['request'] as { file: string }).file), ['m.md'])
    assert.deepEqual(fake.focused, [appa.window])
    local.end(0)
  })

  test('a folder is lent to the app for folders as a root; what nothing here opens is not handed to a program, the desktop says so', async () => {
    const { desktop, launchers, fake, local, handedToSystem } = await started(tree)
    await desktop.link.call('page', 'shown', [])
    desktop.link.pump()
    fake.emit({ type: 'hostopen', files: ['/dirs/usb', '/elsewhere/tool.bin'] })
    await settle()
    const finder = launchers.find((l) => l.session.found?.app.id === 'finder')!
    assert.deepEqual(finder.link.welcome.request, { kind: 'open-folder', root: 'finder:/dirs/usb' })
    assert.deepEqual(finder.link.pump().filter((e) => e.type === 'lend').map((e) => e['name']), ['finder:/dirs/usb'])
    assert.deepEqual(handedToSystem, [])
    const told = desktop.link.pump().filter((e) => e.type === 'notification')
    assert.deepEqual(told.map((e) => [e['title'], e['body'], e['app']]), [['No app here opens tool.bin', '/elsewhere/tool.bin', null]])
    local.end(0)
  })
})

describe('desktop services in the local session', () => {
  test('a call goes to the providing service with its callbacks renumbered, and the answer comes back', async () => {
    const { desktop, launchers, services, local } = await started()
    await desktop.link.call('apps', 'open', ['appa'])
    const appa = launchers[1]!
    const clock = services[0]!
    const answer = appa.link.call('clock', 'watch', [{ __acdeFn: 7 }])
    const call = clock.take().find((e) => e.type === 'call')!
    assert.deepEqual([call['service'], call['method'], call['caller']], ['clock', 'watch', { kind: 'app', app: 'appa', instance: 1 }])
    const global = ((call['args'] as unknown[])[0] as { __acdeFn: number }).__acdeFn
    clock.link.send({ invoke: { fn: global, args: ['tick'] } })
    assert.deepEqual(appa.link.pump().filter((e) => e.type === 'invoke').map((e) => [e['fn'], e['args']]), [[7, ['tick']]])
    clock.link.send({ id: call['id'], ok: 'watching' })
    assert.equal(await answer, 'watching')
    appa.link.send({ release: { fn: 7 } })
    assert.deepEqual(clock.take().filter((e) => e.type === 'release').map((e) => e['fn']), [global])
    local.end(0)
  })

  test('a reserved name a service provides is dropped; an app that does not list the service is refused', async () => {
    const { desktop, launchers, local } = await started()
    assert.equal(Object.hasOwn(desktop.link.welcome.services ?? {}, 'apps'), false)
    await desktop.link.call('apps', 'open', ['appb'])
    await assert.rejects(launchers[1]!.link.call('clock', 'now', []), { status: 403, message: /list that service's name in the services of APPB/ } as never)
    await assert.rejects(launchers[1]!.link.call('weather', 'now', []), { status: 403 } as never)
    local.end(0)
  })

  test('a service calls only the shell modules its grant lists', async () => {
    const { services, local } = await started()
    const notes = services[1]!
    await assert.rejects(notes.link.call('packages', 'refresh', []), { status: 403 } as never)
    await assert.rejects(notes.link.call('windows', 'focus', [1]), { status: 501 } as never)
    assert.ok(Array.isArray(await notes.link.call('apps', 'list', [])))
    local.end(0)
  })
})

describe('host window events and dev requests in the local session', () => {
  test('per-window events go to the window\'s owner; the rest to the desktop; app shortcuts to the app', async () => {
    const { desktop, launchers, fake, local } = await started()
    await desktop.link.call('apps', 'open', ['appa'])
    const appa = launchers[1]!
    fake.emit({ type: 'windowcloserequest', window: appa.window })
    fake.emit({ type: 'shortcut', window: appa.window, key: 'mod+s', title: 'app' })
    fake.emit({ type: 'windowactivate', window: appa.window })
    fake.emit({ type: 'shortcut', window: 1, key: 'mod+space', title: 'desktop' })
    assert.deepEqual(appa.seen.map((e) => e.type), ['windowcloserequest', 'shortcut'])
    assert.deepEqual(desktop.seen.map((e) => e.type), ['windowactivate', 'shortcut'])
    local.end(0)
  })

  test('an app window that goes away is remembered where it was, and a new grant for it (a reload) asks for that place', async () => {
    const { desktop, launchers, fake, local } = await started()
    await desktop.link.call('apps', 'open', ['appa'])
    const appa = launchers[1]!
    desktop.seen.length = 0
    fake.emit({ type: 'windowgone', window: appa.window, x: 100, y: 120, width: 640, height: 480 })
    assert.deepEqual(appa.seat.grant!(), { mode: 'free', rect: [100, 120, 640, 480] })
    assert.deepEqual(desktop.seen.map((e) => e.type), [])
    local.end(0)
  })

  test('webs answers for every page; a request naming a web goes to that page; reload of one app goes to it', async () => {
    const { desktop, launchers, fake, local } = await started()
    await desktop.link.call('apps', 'open', ['appa'])
    const appa = launchers[1]!
    fake.emit({ type: 'devrequest', key: JSON.stringify({ id: 3, op: 'webs' }) })
    await tick()
    const [id, ok, payload] = fake.responses[0]!
    assert.deepEqual([id, ok], [3, true])
    assert.deepEqual((JSON.parse(payload) as { webs: { name: string }[] }).webs.map((w) => w.name), ['desktop', 'appa#1'])
    fake.emit({ type: 'devrequest', key: JSON.stringify({ id: 4, op: 'eval', web: 'appa', code: '1' }) })
    await tick()
    assert.deepEqual(appa.seen.filter((e) => e.type === 'devrequest').map((e) => JSON.parse(String(e['key'])).id), [4])
    fake.emit({ type: 'devrequest', key: JSON.stringify({ id: 5, op: 'eval', web: 'zzz', code: '1' }) })
    await tick()
    assert.equal(fake.responses.find((r) => r[0] === 5)?.[1], false)
    fake.emit({ type: 'devreload', key: 'appa' })
    assert.ok(appa.seen.some((e) => e.type === 'devreload'))
    fake.emit({ type: 'devrequest', key: JSON.stringify({ id: 6, op: 'open', name: 'APPB' }) })
    await tick()
    assert.match(fake.responses.find((r) => r[0] === 6)![2], /opened appb/)
    local.end(0)
  })

  test('a build result goes to the running pages of that app, to the desktop when none runs, and a desktop build to the desktop', async () => {
    const { desktop, launchers, fake, local } = await started()
    await desktop.link.call('apps', 'open', ['appa'])
    const appa = launchers[1]!
    desktop.seen.length = 0
    fake.emit({ type: 'devbuild', key: 'appa', data: { error: 'boom' } })
    assert.deepEqual(appa.seen.filter((e) => e.type === 'devbuild').map((e) => e['key']), ['appa'])
    assert.deepEqual(desktop.seen.map((e) => e.type), [])
    fake.emit({ type: 'devbuild', key: 'appb', data: { error: 'boom' } })
    fake.emit({ type: 'devbuild', data: { error: 'boom' } })
    assert.deepEqual(desktop.seen.filter((e) => e.type === 'devbuild').map((e) => e['key'] ?? null), ['appb', null])
    assert.equal(appa.seen.filter((e) => e.type === 'devbuild').length, 1)
    local.end(0)
  })

  test('a rebuilt desktop: the services end and start again from a fresh module, then the desktop reloads', async () => {
    const { desktop, services, fake, local } = await started()
    const clock = services[0]!
    clock.take()
    fake.emit({ type: 'devreload' })
    for (let i = 0; i < 20 && services.length < 4; i++) await tick()
    assert.deepEqual(services.map((s) => [s.welcome.name, s.generation]), [['desk.clock', 0], ['desk.notes', 0], ['desk.clock', 1], ['desk.notes', 1]])
    for (let i = 0; i < 20 && !desktop.seen.some((e) => e.type === 'devreload'); i++) await tick()
    assert.ok(desktop.seen.some((e) => e.type === 'devreload'))
    await desktop.link.call('apps', 'open', ['appa'])
    const answer = desktop.link.call('clock', 'now', [])
    assert.ok(services[2]!.take().some((e) => e.type === 'call'))
    assert.deepEqual(services[0]!.take().filter((e) => e.type === 'call'), [])
    void answer.catch(() => null)
    local.end(0)
  })

  test('the one DevTools endpoint lists every page: each launcher publishes its own targets and the session merges them', async () => {
    const { desktop, launchers, published, local } = await started()
    await desktop.link.call('apps', 'open', ['appa'])
    const target = (title: string) => ({ id: title, kind: 'page' as const, title, url: '' })
    desktop.seat.devtools!.targets([target('desk')])
    launchers[1]!.seat.devtools!.targets([target('appa')])
    assert.deepEqual(published.at(-1), ['desk', 'appa'])
    launchers[1]!.end(0)
    await tick()
    assert.deepEqual(published.at(-1), ['desk'])
    local.end(0)
  })

  test('quit from acdev ends the session; ending closes the apps', async () => {
    const { desktop, launchers, fake, running } = await started()
    await desktop.link.call('apps', 'open', ['appa'])
    fake.emit({ type: 'quit' })
    assert.equal(await running, 0)
    assert.equal(await launchers[1]!.ended, 0)
  })
})

test('ShellHub: a view owns the windows it was granted until it releases them', () => {
  const fake = new FakeShell()
  const routed: [string, boolean][] = []
  const hub = new ShellHub(fake.shell, (event, owner) => routed.push([event.type, owner !== null]))
  const view = hub.view()
  const { window } = view.shell.grant({ mode: 'free' })
  assert.equal(hub.owner(window), view)
  fake.emit({ type: 'windowcloserequest', window })
  view.shell.release!(window)
  assert.equal(hub.owner(window), null)
  fake.emit({ type: 'windowcloserequest', window })
  assert.deepEqual(routed, [['windowcloserequest', true], ['windowcloserequest', false]])
})

describe('development reloads in the local session', () => {
  test('a reload of an app takes the manifest as it is now: a capability added while it runs is granted', async () => {
    const tree: Record<string, string> = { ...TREE }
    const { desktop, launchers, local } = await started(tree)
    await desktop.link.call('apps', 'open', ['appa'])
    const appa = launchers[1]!
    assert.equal(appa.seat.fresh()!.grants.network, false)
    tree['/work/appa/package.json'] = pkg('appa', { apps: [app('appa', { capabilities: { network: true, fs: { roots: ['documents'] } } })] })
    const fresh = appa.seat.fresh()!
    assert.equal(fresh.grants.network, true)
    assert.equal(fresh.found.app.capabilities.network, true)
    assert.deepEqual(fresh.tier?.shell, [])
    local.end(0)
  })
})

describe('the desktop backend in the local session (#59)', () => {
  const backendDesk = pkg('desk', {
    desktops: [{
      id: 'desk', name: 'Desk', entry: 'index.html', backend: { unit: 'acdes-session-agent@', program: { entry: 'dist/backend/main.js', args: ['serve'] } },
      services: [{ name: 'clock', backend: 'desktop' }, 'notes'],
    }],
    services: [{ name: 'clock', module: 'services/clock.js' }, { name: 'notes', module: 'services/notes.js' }],
  })
  const tree = { ...TREE, '/work/desk/package.json': backendDesk, '/work/desk/dist/backend/main.js': '' }

  test('a service with a role gets up as it is now, hears it change, and connects; one without a role has no connectBackend', async () => {
    const lines: ((line: string) => void)[] = []
    const written: string[] = []
    const stopped: number[] = []
    const processes = {
      spawn: (argv: readonly string[], _env: unknown, _cwd: string, exit: (c: number | null, s: number | null) => void, line: (l: string) => void) => {
        assert.deepEqual(argv, ['/bin/bun', '--no-install', '/work/desk/dist/backend/main.js', 'serve'])
        lines.push(line)
        exits.push(exit)
        return 77
      },
      write: (_pid: number, line: string) => written.push(line) > 0,
      close: (pid: number) => {
        stopped.push(pid)
        queueMicrotask(() => exits[0]!(0, null))
      },
      end: () => Promise.resolve(true),
    }
    const exits: ((c: number | null, s: number | null) => void)[] = []
    const { services, local, running } = await started(tree, { desktopBackend: { processes, bun: () => '/bin/bun', env: { HOME: '/home/dev', XDG_RUNTIME_DIR: '/run/user/501' } } })
    const clock = services.find((s) => s.welcome.name === 'desk.clock')!
    const notes = services.find((s) => s.welcome.name === 'desk.notes')!
    assert.deepEqual(clock.welcome.backend, { role: 'desktop', up: false })
    assert.equal(notes.welcome.backend, undefined)
    assert.equal(notes.link.connectBackend, undefined)
    await assert.rejects(clock.link.connectBackend!(), { status: 503, code: 'service_not_running' } as never)
    lines[0]!(JSON.stringify({ type: 'call', id: 1, service: 'backend', method: 'serve', args: [{ roles: ['desktop'] }] }))
    await tick()
    assert.deepEqual(clock.take().filter((e) => e.type === 'backend'), [{ type: 'backend', up: true }])
    assert.deepEqual(notes.take().filter((e) => e.type === 'backend'), [])
    const link = await clock.link.connectBackend!()
    const event = JSON.parse(written.at(-1)!) as { event: Record<string, unknown> }
    assert.deepEqual(event.event, { type: 'connection', role: 'desktop', peer: { kind: 'service', desktop: 'desk', package: 'desk', name: 'clock', pid: 4242 }, conn: 1 })
    assert.equal(link.role, 'desktop')
    local.end(0)
    assert.equal(await running, 0)
    assert.deepEqual(stopped, [77], 'the session stops the backend when it ends')
  })

  test('backend.setAppearance (#57) is answered by the session and reaches the desktop and every open app; the choice is kept', async () => {
    const lines: ((line: string) => void)[] = []
    const written: string[] = []
    const processes = {
      spawn: (_argv: readonly string[], _env: unknown, _cwd: string, _exit: unknown, line: (l: string) => void) => (lines.push(line), 78),
      write: (_pid: number, line: string) => written.push(line) > 0,
      close: () => {},
      end: () => Promise.resolve(true),
    }
    const kept = { text: null as string | null }
    const appearanceStore = { read: () => kept.text, write: (text: string) => void (kept.text = text) }
    const { desktop, launchers, local } = await started(tree, { desktopBackend: { processes, bun: () => '/bin/bun', env: { HOME: '/home/dev', XDG_RUNTIME_DIR: '/run/user/501' } }, appearanceStore })
    await desktop.link.call('apps', 'open', ['appa'])
    const heard = async (launcher: FakeLauncher) => {
      const list: unknown[] = []
      const portal = await launcher.seat.appearance!.open()
      portal.watch((change) => list.push(change))
      return list
    }
    const [deskHeard, appHeard] = [await heard(desktop), await heard(launchers[1]!)]
    const answers = () => written.splice(0).map((l) => JSON.parse(l) as Record<string, unknown>).filter((f) => f['type'] === 'answer')
    lines[0]!(JSON.stringify({ type: 'call', id: 1, service: 'backend', method: 'serve', args: [{ roles: ['desktop'] }] }))
    lines[0]!(JSON.stringify({ type: 'call', id: 2, service: 'backend', method: 'setAppearance', args: [{ scheme: 'dark', accent: '#FF6F59', glass: 'medium', reducedTransparency: false }] }))
    lines[0]!(JSON.stringify({ type: 'call', id: 3, service: 'backend', method: 'setAppearance', args: [{ scheme: 'dusk' }] }))
    lines[0]!(JSON.stringify({ type: 'call', id: 4, service: 'backend', method: 'setThemes', args: [{ icons: 'Dopame' }] }))
    lines[0]!(JSON.stringify({ type: 'call', id: 5, service: 'backend', method: 'setLockLook', args: [{ pending: 2 }] }))
    assert.deepEqual(answers().slice(1).map((a) => [a['id'], (a['error'] as Record<string, unknown> | undefined)?.['status'] ?? a['ok']]), [[2, null], [3, 400], [4, null], [5, null]])
    assert.deepEqual(deskHeard, [{ dark: true, accent: '#ff6f59', glass: 1 }])
    assert.deepEqual(appHeard, deskHeard)
    assert.equal(JSON.parse(kept.text!).scheme, 'dark')
    local.end(0)
  })

  test('backend.openWallpaper (#57) seats a page with no capabilities under the desktop; it is shown when ready, pauses and closes', async () => {
    const lines: ((line: string) => void)[] = []
    const written: string[] = []
    const processes = {
      spawn: (_argv: readonly string[], _env: unknown, _cwd: string, _exit: unknown, line: (l: string) => void) => (lines.push(line), 79),
      write: (_pid: number, line: string) => written.push(line) > 0,
      close: () => {},
      end: () => Promise.resolve(true),
    }
    const { desktop, launchers, local, fake } = await started(tree, { desktopBackend: { processes, bun: () => '/bin/bun', env: { HOME: '/home/dev', XDG_RUNTIME_DIR: '/run/user/501' } } })
    const frames = () => written.splice(0).map((l) => JSON.parse(l) as Record<string, unknown>)
    const say = (id: number, method: string, args: unknown) => lines[0]!(JSON.stringify({ type: 'call', id, service: 'backend', method, args: [args] }))
    say(1, 'serve', { roles: ['desktop'] })
    desktop.link.pump()
    frames()
    say(2, 'openWallpaper', { output: 'host', dir: '/work/desk/dist/wall', entry: 'index.html', data: { tone: 'me' } })
    say(3, 'openWallpaper', { output: 'HDMI-A-1', dir: '/work/desk/dist/wall', entry: 'index.html' })
    assert.deepEqual(frames().map((f) => [f['id'], (f['error'] as Record<string, unknown> | undefined)?.['status'] ?? f['ok']]), [[2, null], [3, 404]])
    const wall = launchers.at(-1)!
    const welcome = wall.link.welcome
    assert.deepEqual([welcome.app!.id, welcome.level, welcome.tier.shell, welcome.port], ['backend:wallpaper-host', 'third-party', [], { data: { tone: 'me' } }])
    assert.deepEqual(welcome.resources, [{ prefix: '/', dirs: ['/work/desk/dist/wall/'] }])
    assert.deepEqual([welcome.grants.network, welcome.grants.fs, (welcome.grants as unknown as { display: boolean }).display], [false, null, false])
    assert.deepEqual(wall.seat.grant!(), { background: true })
    assert.ok(fake.granted.some((g) => g.background === true), 'the host window puts it under the desktop')
    assert.deepEqual(desktop.link.pump().filter((e) => e.type === 'windowopen'), [], 'the desktop is not told about it')
    await assert.rejects(wall.link.call('fs', 'list', []), { status: 403 } as never)
    await wall.link.call('window', 'ready', [])
    assert.deepEqual(frames().map((f) => f['event']), [{ type: 'wallpaper', output: 'host', state: 'shown' }])
    await wall.link.connectBackend!()
    assert.deepEqual((frames()[0]!['event'] as Record<string, unknown>)['peer'], { kind: 'window', id: 'wallpaper-host', instance: 1, pid: 4242 })
    say(4, 'pauseWallpaper', { output: 'host', paused: true })
    assert.deepEqual(wall.link.pump().filter((e) => e.type === 'visibility'), [{ type: 'visibility', visible: false }])
    say(5, 'closeWallpaper', { output: 'host' })
    await tick()
    assert.deepEqual(frames().map((f) => f['event'] ?? f['ok']).filter(Boolean), [{ type: 'wallpaper', output: 'host', state: 'gone', reason: 'closed' }])
    local.end(0)
  })
})
