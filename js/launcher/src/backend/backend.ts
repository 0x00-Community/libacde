import { Manifest, type AppManifest } from '@acde/api/manifest'
import { Level, Log } from '../../../page/src/log'
import { PageSource } from '../../../page/src/page'
import { mkdirSync, readDirOr, rmSync, stat } from '../../../page/src/sys/fs'
import { sys } from '../../../page/src/sys/natives'
import { ownRuntimeDir, xdgHome } from '../../../page/src/sys/os'
import { dirname, join, pathList } from '../../../page/src/sys/path'
import { endGroup, process } from '../../../page/src/sys/process'
import { settings, type RuntimeSettings } from '../../../page/src/sys/settings'
import type { Found } from '../app/app'

type Mode = 'channel' | 'sockets'
type Exit = (code: number | null, signal: number | null) => void

export type BackendInit = { readonly channel: true } | { readonly sockets: string } | Record<string, never>

export const BackendPlace = {
  ENV: ['HOME', 'USER', 'PATH', 'LANG', 'LANGUAGE', 'TZ', 'TMPDIR', 'XDG_RUNTIME_DIR'] as readonly string[],
  PLACES: ['XDG_DESKTOP_DIR', 'XDG_DOCUMENTS_DIR', 'XDG_DOWNLOAD_DIR', 'XDG_MUSIC_DIR', 'XDG_PICTURES_DIR', 'XDG_VIDEOS_DIR'] as readonly string[],
  SUN_PATH: { darwin: 104, freebsd: 104, linux: 108 } as Readonly<Record<string, number>>,

  windows(): boolean {
    return sys().spawnBackend !== undefined
  },

  socketDir(id: string, pid = process.pid, root = ownRuntimeDir()): string {
    return BackendPlace.env('ACDE_APP_SOCKETS') || join(root, String(pid), id)
  },

  clearSockets(id: string): void {
    const given = BackendPlace.env('ACDE_APP_SOCKETS')
    const names = given ? readDirOr(given).map((name) => join(given, name)) : [BackendPlace.socketDir(id)]
    for (const path of names) rmSync(path, { recursive: true, force: true })
  },

  dataDir(id: string): string {
    return join(xdgHome('data'), 'acde', 'apps', id)
  },

  stale(names: readonly string[], own: number, alive: (pid: number) => boolean): string[] {
    return names.filter((name) => /^[1-9]\d*$/.test(name) && Number(name) !== own && !alive(Number(name)))
  },

  sweep(): void {
    const root = ownRuntimeDir()
    for (const name of BackendPlace.stale(readDirOr(root), process.pid, (pid) => sys().kill(pid, '0'))) {
      rmSync(join(root, name), { recursive: true, force: true })
    }
  },

  tooLong(socket: string, platform = process.platform): string | null {
    const max = BackendPlace.SUN_PATH[platform] ?? 104
    const bytes = new globalThis.TextEncoder().encode(socket).length
    return bytes < max ? null : `the socket path ${socket} is ${bytes} bytes, the system allows ${max - 1}: use a shorter app id or TMPDIR`
  },

  session(get?: (key: string) => string | undefined, places: string | null = settings().places): Record<string, string> {
    const env: Record<string, string> = {}
    for (const key of [...BackendPlace.ENV, ...BackendPlace.PLACES]) {
      const value = get ? get(key) : BackendPlace.env(key)
      if (value) env[key] = value
    }
    if (places) env['ACDE_PLACES'] = places
    return env
  },

  env(key: string): string | undefined {
    const env = process.env
    if (env[key] !== undefined || process.platform !== 'win32') return env[key]
    const name = Object.keys(env).find((candidate) => candidate.toUpperCase() === key.toUpperCase())
    return name === undefined ? undefined : env[name]
  },

  mode(argv: readonly string[]): Mode {
    return /(^|[\\/])node(\.exe)?$/i.test(argv[0] ?? '') ? 'channel' : 'sockets'
  },

  /** the first `name` (`name.exe` on Windows) in the folders of `path` */
  which(path: string | undefined, name: string): string | null {
    const windows = process.platform === 'win32'
    for (const dir of pathList(path)) {
      const exe = join(dir, windows ? `${name}.exe` : name)
      if (stat(exe)?.isFile) return exe
    }
    return null
  },

  argv(path: string | undefined, preload: string, server: string, prefer?: string): string[] | null {
    const windows = process.platform === 'win32'
    const find = (name: string) => BackendPlace.which(path, name)
    const href = windows ? `file:///${encodeURI(preload.replaceAll('\\', '/'))}` : new globalThis.URL(`file://${preload}`).href
    for (const name of prefer === 'node' ? ['node', 'bun'] : ['bun', 'node']) {
      const exe = find(name)
      if (exe) return name === 'bun' ? [exe, '--preload', preload, server] : [exe, '--import', href, server]
    }
    return null
  },

  inspector(given: Pick<RuntimeSettings, 'dev' | 'inspectBackend'> = settings()): number | string | null {
    const port = given.inspectBackend
    if (!given.dev || port === null) return null
    return /^\d{1,5}$/.test(port) && Number(port) <= 65535 ? Number(port) : `inspect-backend ${port} is not a port (0 to 65535); no debugger`
  },

  inspected(argv: readonly string[], port: number | null): string[] {
    const [exe, ...rest] = argv
    return port === null || exe === undefined ? [...argv] : [exe, `--inspect=127.0.0.1:${port}`, ...rest]
  },

  init(app: AppManifest): BackendInit {
    if (!app.backend) return {}
    if (!BackendPlace.windows()) return { sockets: BackendPlace.socketDir(app.id) }
    const argv = BackendPlace.argv(BackendPlace.env('PATH'), 'acde-listen.js', 'server.js', app.backend.runtime ?? settings().backendRuntime ?? undefined)
    if (argv && BackendPlace.mode(argv) === 'channel') return { channel: true }
    const base = BackendPlace.env('XDG_RUNTIME_DIR') || BackendPlace.env('TMP') || BackendPlace.env('TEMP') || ''
    return { sockets: join(base, 'acde', 'b') }
  },
}

export type CallError = Error & { status?: number; code?: string }

export interface BackendHost {
  call(name: string, args: Readonly<Record<string, unknown>>): unknown
  started?(): void
  ended?(): void
}

export type ExitPolicy = (code: number | null, signal: number | null) => 'restart' | 'end'

export const BackendCalls = {
  ENV: 'ACDE_APP_CALLS',

  take(line: string, host: BackendHost | null, answer: (text: string, waiting: boolean) => void, report: (line: string) => void): void {
    let given: { id?: unknown; call?: unknown; args?: unknown; wait?: unknown }
    try {
      given = JSON.parse(line) as typeof given
    } catch {
      return report('a call from the backend is not JSON; left unanswered')
    }
    const { id, call, args, wait } = given ?? {}
    if (typeof id !== 'number' || !Number.isSafeInteger(id) || typeof call !== 'string') return report('a call from the backend has no id or name; left unanswered')
    const waiting = wait === true
    const reply = (fields: object) => answer(`${JSON.stringify({ id, ...fields })}\n`, waiting)
    const failed = (error: CallError) => reply({
      ok: false, error: { message: error.message, code: error.code ?? 'failed', ...(error.status !== undefined && { status: error.status }) },
    })
    if (!host) return failed(Object.assign(new Error(`${call}: this session answers no calls from backends`), { status: 501, code: 'unsupported' }))
    const named = args !== null && typeof args === 'object' && !Array.isArray(args) ? (args as Record<string, unknown>) : {}
    Promise.resolve()
      .then(() => host.call(call, named))
      .then((value) => reply({ ok: true, value: value ?? null }), failed)
  },
}

export interface BackendHandle {
  readonly running: boolean
  readonly keepsOnReload: boolean
  init(): BackendInit
  start(): void
  restart(found?: Found): Promise<void>
  close(): Promise<void>
}

export type ReloadCause = 'built' | 'same' | 'page' | 'navigation'

export const BackendReload = {
  ofDev(data: unknown): ReloadCause {
    return typeof data === 'object' && data !== null && (data as Record<string, unknown>)['backend'] === 'same' ? 'same' : 'built'
  },

  ofPage(given: unknown): ReloadCause {
    return typeof given === 'object' && given !== null && (given as { navigation?: unknown }).navigation === true ? 'navigation' : 'page'
  },

  apply(backend: BackendHandle | null, cause: ReloadCause, found?: Found): void {
    if (!backend) return
    const keeps = cause === 'same' || cause === 'navigation' || (cause === 'page' && backend.keepsOnReload)
    if (!keeps || !backend.running) void backend.restart(found)
  },
}

export class AppBackend implements BackendHandle {
  static of(found: Found, host: BackendHost | null = null): BackendHandle {
    if (BackendPlace.env(SessionBackend.ENV) === 'shared') return new SessionBackend(found.app.id)
    return SharedBackend.acquire(found, host)
  }

  readonly keepsOnReload: boolean = false

  static readonly RESTARTS = 3
  static readonly CRASH_WINDOW_MS = 60_000
  static readonly RESTART_MS = 500
  static readonly STOP_MS = 3000

  #found: Found
  #pid: number | null = null
  #ended: Promise<void> = Promise.resolve()
  #end: () => void = () => undefined
  #generation = 0
  #crashes: number[] = []
  readonly #host: BackendHost | null
  readonly #policy: ExitPolicy
  readonly #over: () => void
  readonly #gaveUp: () => void

  constructor(
    found: Found, host: BackendHost | null = null, policy: ExitPolicy = () => 'restart', over: () => void = () => undefined,
    gaveUp: () => void = () => undefined,
  ) {
    this.#found = found
    this.#host = host
    this.#policy = policy
    this.#over = over
    this.#gaveUp = gaveUp
  }

  get #app(): AppManifest {
    return this.#found.app
  }

  get #name(): string {
    return `${this.#app.id}#backend`
  }

  #report(line: string, level = Level.Info): void {
    Log.write(level, 'acde_host', `[${this.#name}] ${line}`)
  }

  init(): BackendInit {
    return BackendPlace.init(this.#app)
  }

  get running(): boolean {
    return this.#pid !== null
  }

  start(): void {
    if (!this.#app.backend || this.#pid !== null) return
    this.#crashes = []
    const sockets = BackendPlace.windows() ? null : BackendPlace.socketDir(this.#app.id)
    if (!this.#prepare(sockets)) return
    this.#spawn(++this.#generation)
  }

  async restart(found: Found = this.#found): Promise<void> {
    await this.stop()
    this.#found = found
    this.start()
  }

  async stop(): Promise<void> {
    this.#generation++
    const pid = this.#pid
    if (pid === null) return
    const stopBackend = sys().stopBackend
    if (stopBackend) stopBackend(pid, AppBackend.STOP_MS)
    await Promise.all([this.#ended, stopBackend ? null : endGroup(pid, AppBackend.STOP_MS)])
    if (!BackendPlace.windows()) BackendPlace.clearSockets(this.#app.id)
    this.#report('stopped')
  }

  async close(): Promise<void> {
    await this.stop()
    if (BackendPlace.windows()) return
    const own = join(ownRuntimeDir(), String(process.pid))
    if (readDirOr(own).length === 0) rmSync(own, { recursive: true, force: true })
  }

  #prepare(sockets: string | null): boolean {
    const tooLong = sockets && BackendPlace.tooLong(join(sockets, `${this.#app.backend!.port}.sock`))
    if (tooLong) return this.#refuse(tooLong)
    try {
      if (sockets) {
        BackendPlace.sweep()
        mkdirSync(ownRuntimeDir(), { recursive: true, mode: 0o700 })
        mkdirSync(sockets, { recursive: true, mode: 0o700 })
        for (const name of readDirOr(sockets)) if (name.endsWith('.sock')) rmSync(join(sockets, name), { force: true })
      }
      mkdirSync(BackendPlace.dataDir(this.#app.id), { recursive: true })
    } catch (error) {
      return this.#refuse((error as Error).message)
    }
    return true
  }

  #refuse(why: string): false {
    this.#report(`not started: ${why}`, Level.Warn)
    return false
  }

  #command(): { argv: string[]; preload: string } | string {
    const entry = this.#app.backend!.entry
    const server = PageSource.file(entry, this.#found.resources)
    if (!server) return `no file for ${entry}`
    const preload = join(dirname(server), 'acde-listen.js')
    if (!stat(preload)?.isFile) return `no acde-listen.js beside ${server} (built by an older acdev: acdev build it again)`
    const { spawn, spawnBackend } = sys()
    if (!spawn && !spawnBackend) return 'this runtime cannot start processes'
    const argv = BackendPlace.argv(BackendPlace.env('PATH'), preload, server, this.#app.backend!.runtime ?? settings().backendRuntime ?? undefined)
    if (!argv) return 'neither bun nor node is on PATH'
    const inspector = BackendPlace.inspector()
    if (typeof inspector === 'string') this.#report(inspector, Level.Warn)
    return { argv: BackendPlace.inspected(argv, typeof inspector === 'number' ? inspector : null), preload }
  }

  #env(): Record<string, string> {
    const env = BackendPlace.session()
    const { id, backend } = this.#app
    const data = BackendPlace.dataDir(id)
    for (const [name, value] of Object.entries(backend!.env ?? {})) {
      // a manifest checked by an older validator may still name one
      if (Manifest.reservedBackendEnv(name)) this.#report(`backend.env: ${name} is not an app's to set; left out`, Level.Warn)
      else env[name] = value.replaceAll('${ACDE_APP_DATA}', data)
    }
    Object.assign(env, sys().proxyEnv(), { ACDE_APP_ID: id, ACDE_APP_DATA: data, PORT: String(backend!.port), NODE_ENV: 'production' })
    if (!BackendPlace.windows()) env['ACDE_APP_SOCKETS'] = BackendPlace.socketDir(id)
    if (this.#calls) env[BackendCalls.ENV] = 'fd'
    return env
  }

  get #calls(): boolean {
    return !BackendPlace.windows() && sys().answer !== undefined
  }

  #spawn(generation: number): void {
    const command = this.#command()
    if (typeof command === 'string') return void this.#refuse(command)
    this.#ended = new Promise((done) => {
      this.#end = done
    })
    try {
      this.#pid = this.#launch(command.argv, command.preload, (code, signal) => this.#exited(generation, code, signal))
    } catch (error) {
      this.#end()
      return void this.#refuse((error as Error).message)
    }
    const inspector = command.argv.find((arg) => arg.startsWith('--inspect='))?.slice('--inspect='.length)
    const debug = inspector === undefined ? '' : `, its debugger on ${inspector.endsWith(':0') ? 'a free port of 127.0.0.1' : inspector}`
    this.#report(`started (pid ${this.#pid}, port ${this.#app.backend!.port}${debug})`)
  }

  #launch(argv: string[], preload: string, onExit: Exit): number {
    const options = { cwd: BackendPlace.dataDir(this.#app.id), env: this.#env(), prefix: `[${this.#name}] ` }
    const { spawn, spawnBackend } = sys()
    if (spawnBackend) return spawnBackend(argv, { ...options, app: this.#app.id, mode: BackendPlace.mode(argv), preload }, onExit)
    if (!this.#calls) return spawn!(argv, options, onExit)
    let pid = 0
    const answer = (text: string, waiting: boolean) => void sys().answer?.(pid, text, waiting)
    const called = (line: string) => BackendCalls.take(line, this.#host, answer, (why) => this.#report(why, Level.Warn))
    pid = spawn!(argv, { ...options, calls: true }, onExit, undefined, called)
    return pid
  }

  #exited(generation: number, code: number | null, signal: number | null): void {
    const pid = this.#pid
    this.#pid = null
    this.#end()
    if (generation !== this.#generation) return
    const leftovers = pid === null || sys().stopBackend ? Promise.resolve() : endGroup(pid, AppBackend.STOP_MS)
    const why = signal === null ? `exit ${code}` : `signal ${signal}`
    if (this.#policy(code, signal) === 'end') {
      this.#generation++
      void leftovers.then(() => {
        if (!BackendPlace.windows()) BackendPlace.clearSockets(this.#app.id)
      })
      this.#report(`ended (${why})`)
      return this.#over()
    }
    const now = Date.now()
    this.#crashes = [...this.#crashes.filter((time) => now - time < AppBackend.CRASH_WINDOW_MS), now]
    if (this.#crashes.length > AppBackend.RESTARTS) {
      this.#report(`stopped ${this.#crashes.length} times in a minute (${why}); not started again until the app reloads`, Level.Warn)
      this.#gaveUp()
      return
    }
    this.#report(`stopped (${why}); starting it again`, Level.Warn)
    setTimeout(() => {
      void leftovers.then(() => {
        if (generation === this.#generation && this.#pid === null) this.#spawn(generation)
      })
    }, AppBackend.RESTART_MS)
  }
}

type Shared = {
  backend: AppBackend
  users: number
  restarting: Promise<void> | null
  readonly host: BackendHost | null
  readonly self: boolean
  readonly perWindow: boolean
}

export class SharedBackend implements BackendHandle {
  static readonly #shared = new Map<string, Shared>()
  static LINGER_MS = 0
  readonly #id: string
  #closed = false

  private constructor(id: string) {
    this.#id = id
  }

  static acquire(found: Found, host: BackendHost | null = null): SharedBackend {
    const id = found.app.id
    const entry = SharedBackend.#shared.get(id)
    if (entry) entry.users++
    else SharedBackend.#shared.set(id, SharedBackend.#made(found, host))
    return new SharedBackend(id)
  }

  static #made(found: Found, host: BackendHost | null): Shared {
    const id = found.app.id
    const lifetime = found.app.backend?.lifetime
    const self = lifetime === 'self'
    const policy: ExitPolicy = () => (self ? 'end' : 'restart')
    const over = () => {
      if (SharedBackend.#shared.get(id) === entry) SharedBackend.#shared.delete(id)
      entry.host?.ended?.()
    }
    const entry: Shared = {
      backend: new AppBackend(found, host, policy, over), users: 1, restarting: null, host, self, perWindow: lifetime !== 'app' && !self,
    }
    return entry
  }

  static users(id: string): number {
    return SharedBackend.#shared.get(id)?.users ?? 0
  }

  static alone(id: string): boolean {
    const entry = SharedBackend.#shared.get(id)
    return entry !== undefined && entry.self && entry.users === 0 && entry.backend.running
  }

  static async stopAll(): Promise<void> {
    const left = [...SharedBackend.#shared.entries()].filter(([, entry]) => entry.users === 0 || entry.self)
    for (const [id] of left) SharedBackend.#shared.delete(id)
    await Promise.all(left.map(async ([, entry]) => {
      await entry.backend.close()
      entry.host?.ended?.()
    }))
  }

  get #entry() {
    return SharedBackend.#shared.get(this.#id)
  }

  get running(): boolean {
    return this.#entry?.backend.running ?? false
  }

  get keepsOnReload(): boolean {
    const entry = this.#entry
    return !entry?.perWindow || entry.users > 1
  }

  init(): BackendInit {
    return this.#entry!.backend.init()
  }

  start(): void {
    const entry = this.#entry
    if (this.#closed || !entry) return
    const was = entry.backend.running
    entry.backend.start()
    if (entry.self && !was && entry.backend.running) entry.host?.started?.()
  }

  restart(found?: Found): Promise<void> {
    const entry = this.#entry
    if (!entry || this.#closed) return Promise.resolve()
    entry.restarting ??= entry.backend.restart(found).finally(() => (entry.restarting = null))
    return entry.restarting
  }

  async close(): Promise<void> {
    if (this.#closed) return
    this.#closed = true
    const entry = this.#entry
    if (!entry) return
    entry.users--
    if (entry.users > 0 || (entry.self && entry.backend.running)) return
    if (SharedBackend.LINGER_MS > 0) return void setTimeout(() => void SharedBackend.#retire(this.#id, entry), SharedBackend.LINGER_MS)
    await SharedBackend.#retire(this.#id, entry)
  }

  static async #retire(id: string, entry: Shared): Promise<void> {
    if (entry.users > 0 || SharedBackend.#shared.get(id) !== entry) return
    SharedBackend.#shared.delete(id)
    await entry.backend.close()
    if (entry.self) entry.host?.ended?.()
  }
}

export class SessionBackend implements BackendHandle {
  static readonly ENV = 'ACDE_APP_BACKEND'
  readonly running = true
  readonly keepsOnReload = true
  readonly #id: string

  constructor(id: string) {
    this.#id = id
  }

  init(): BackendInit {
    return { sockets: BackendPlace.socketDir(this.#id) }
  }

  start(): void {}

  restart(): Promise<void> {
    return Promise.resolve()
  }

  close(): Promise<void> {
    return Promise.resolve()
  }
}
