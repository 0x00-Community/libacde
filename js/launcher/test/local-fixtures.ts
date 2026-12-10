import { bindNatives } from '../../page/src/sys/natives.ts'
import { NO_SETTINGS } from '../../page/src/sys/settings.ts'
import type { ShellEvent } from '../src/app/events.ts'
import type { Session, Welcome } from '../src/manager/manager.ts'
import type { Grant, GrantOptions, LauncherShell } from '../src/shell.ts'
import type { LocalLink } from '../src/local/link.ts'
import { LocalRegistry, type LocalFiles } from '../src/local/registry.ts'
import { LocalSession, type Seat, type SeatedLauncher, type ServiceRunner } from '../src/local/session.ts'
import { LocalOpener } from '../src/local/open.ts'
import { packageResources } from './package-resources.ts'

const env = { HOME: '/home/dev', XDG_STATE_HOME: '/state' }
const given = { ...NO_SETTINGS, storage: '/storage', places: '/docs' }
const made: string[] = []
bindNatives({
  host: { logEnabled: () => false, log: () => {} },
  sys: {
    packageResources,
    platform: 'darwin', argv: [], pid: 4242, env: () => env, settings: () => given, stderr: () => {}, homedir: () => '/home/dev',
    mkdir: (path: string) => void made.push(path), chmod: () => {},
    realpath: (path: string) => path.replace(/\/link$/, '/real'),
    languages: () => [],
    stat: (path: string) => {
      if (path === '/work/desk/dist/wall') return { isFile: false, isDirectory: true, isSymbolicLink: false, size: 0, mtimeMs: 1, mode: 0o755 }
      if (path === '/work/desk/dist/wall/index.html') return { isFile: true, isDirectory: false, isSymbolicLink: false, size: 1, mtimeMs: 1, mode: 0o644 }
      return null
    },
    lendPaths: (app: string, paths: readonly string[]) =>
      paths.map((path) => ({ name: `${app}:${path}`, label: path.split('/').at(-1)!, kind: path.startsWith('/dirs/') ? 'directory' : 'file', writable: true })),
  },
} as never)

export const app = (id: string, extra: object = {}) => ({ id, label: id.toUpperCase(), icon: 'apps', entry: '/index.html', ...extra })
export const dev = (path: string[]) => ({ dev: path, system: [], user: null })
export const pkg = (name: string, acde: object) => JSON.stringify({ name, acde: { apiLevel: 1, ...acde } })

export function files(given: Record<string, string>, extra: readonly string[] = []): LocalFiles {
  return {
    readText: (path) => given[path] ?? null,
    readDir: (dir) => [...new Set(Object.keys(given).filter((p) => p.startsWith(`${dir}/`)).map((p) => p.slice(dir.length + 1).split('/')[0]!))],
    isFile: (path) => path in given || extra.includes(path),
  }
}

export const DESK = pkg('desk', {
  desktops: [{ id: 'desk', name: 'Desk', entry: 'index.html', services: ['clock', { name: 'notes', modules: ['windows'] }, 'missing'] }],
  services: [{ name: 'clock', module: 'services/clock.js' }, { name: 'notes', module: 'services/notes.js' }],
  apps: [app('settings', { capabilities: { windows: true, network: true, terminal: true } })],
})

export const TREE = {
  '/work/desk/package.json': DESK,
  '/work/appa/package.json': pkg('appa', {
    apps: [app('appa', {
      requests: ['greet'], services: ['clock'], icon: '/img/a.svg', mimeTypes: ['text/markdown', 'image/*'], capabilities: { fs: { roots: ['documents'] } },
    })],
    assets: { '/img/': ['art'] },
  }),
  '/work/appb/package.json': pkg('appb', {
    apps: [app('appb', { capabilities: { open: ['appa', 'appb'], terminal: true, windows: true, fs: { roots: ['documents', 'nowhere'] } } }), app('appa')],
  }),
}

export class FakeShell {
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

export class FakeLauncher implements SeatedLauncher {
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
    const web = { name, app: this.session.found?.app.id ?? null, kind: this.session.kind, window: this.window, title: this.session.label }
    return Promise.resolve({ webs: [web] })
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
export const tick = () => new Promise((resolve) => setTimeout(resolve, 0))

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
    settings: given,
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

export async function started(tree?: Record<string, string>, extra?: Partial<ConstructorParameters<typeof LocalSession>[0]>) {
  const s = session(tree, extra)
  for (let i = 0; i < 20 && s.launchers.length === 0; i++) await tick()
  const desktop = s.launchers[0]!
  return { ...s, desktop }
}
