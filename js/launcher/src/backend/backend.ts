import { Manifest, type AppManifest } from '@acde/api/manifest'
import { Level, Log } from '../../../page/src/log'
import { readDirOr, rmSync, stat } from '../../../page/src/sys/fs'
import { sys } from '../../../page/src/sys/natives'
import { ownRuntimeDir, xdgHome } from '../../../page/src/sys/os'
import { join, pathList } from '../../../page/src/sys/path'
import { process } from '../../../page/src/sys/process'
import type { Found } from '../app/app'

export type BackendInit = { readonly backendRoute?: string }

let nextRoute = 0

export const BackendPlace = {
  socketDir(id: string, pid = process.pid, root = ownRuntimeDir()): string {
    return join(root, String(pid), id)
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

  env(key: string): string | undefined {
    const env = process.env
    if (env[key] !== undefined || process.platform !== 'win32') return env[key]
    const name = Object.keys(env).find((candidate) => candidate.toUpperCase() === key.toUpperCase())
    return name === undefined ? undefined : env[name]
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


}

export type CallError = Error & { status?: number; code?: string }

export interface BackendHost {
  call(name: string, args: Readonly<Record<string, unknown>>): unknown
  started?(): void
  ended?(): void
}

export type ExitPolicy = (code: number | null, signal: number | null) => 'restart' | 'end'

export const BackendCalls = {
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

export type ReloadCause = 'page' | 'navigation'

export const BackendReload = {
  ofPage(given: unknown): ReloadCause {
    return typeof given === 'object' && given !== null && (given as { navigation?: unknown }).navigation === true ? 'navigation' : 'page'
  },

  apply(backend: BackendHandle | null, cause: ReloadCause): void {
    if (!backend) return
    if (cause === 'navigation') return backend.start()
    if (!backend.keepsOnReload) void backend.restart()
  },
}

export class AppBackend implements BackendHandle {
  static of(found: Found, host: BackendHost | null = null): BackendHandle {
    const lifetime = found.app.backend?.lifetime
    return lifetime === 'app' || lifetime === 'self' ? SharedBackend.acquire(found, host) : new AppBackend(found, host)
  }

  readonly keepsOnReload: boolean = false

  static readonly RESTARTS = 3
  static readonly CRASH_WINDOW_MS = 60_000
  static readonly RESTART_MS = 500
  static readonly STOP_MS = 3000

  #found: Found
  readonly #route = `app-backend:${++nextRoute}`
  #running = false
  #ended: Promise<void> = Promise.resolve()
  #end: () => void = () => undefined
  #generation = 0
  #crashes: number[] = []
  readonly #host: BackendHost | null
  readonly #policy: ExitPolicy
  readonly #over: () => void

  constructor(found: Found, host: BackendHost | null = null, policy: ExitPolicy = () => 'restart', over: () => void = () => undefined) {
    this.#found = found
    this.#host = host
    this.#policy = policy
    this.#over = over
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
    return this.#app.backend ? { backendRoute: this.#route } : {}
  }

  get running(): boolean {
    return this.#running
  }

  start(): void {
    if (!this.#app.backend || this.#running) return
    this.#crashes = []
    this.#spawn(++this.#generation)
  }

  async restart(found: Found = this.#found): Promise<void> {
    await this.stop()
    this.#found = found
    this.start()
  }

  async stop(): Promise<void> {
    this.#generation++
    if (!this.#running) return
    sys().stopAppBackend?.(this.#route)
    await this.#ended
  }

  async close(): Promise<void> {
    await this.stop()
    this.#forget()
  }

  #forget(): void {
    sys().endAppBackend?.(this.#route)
  }

  #spawn(generation: number): void {
    const { backend, id } = this.#app
    const start = sys().startAppBackend
    if (!backend || !start) return this.#forget()
    const dirs = this.#found.resources.find(({ prefix }) => prefix === `/app/${id}/backend/`)?.dirs
    if (!dirs?.length) {
      this.#forget()
      return this.#report('not started: backend assets are missing', Level.Warn)
    }
    const data = BackendPlace.dataDir(id)
    const env = Object.fromEntries(Object.entries(backend.env ?? {})
      .filter(([name]) => !Manifest.reservedBackendEnv(name))
      .map(([name, value]) => [name, value.replaceAll('${ACDE_APP_DATA}', data)]))
    this.#ended = new Promise((done) => { this.#end = done })
    try {
      start({ route: this.#route, app: id, root: this.#found.dir, entry: backend.entry, dirs, port: backend.port ?? 3000, data, env },
        (code, signal) => this.#exited(generation, code, signal),
        (line) => BackendCalls.take(line, this.#host, (text) => sys().answerAppBackend?.(this.#route, text), (why) => this.#report(why, Level.Warn)))
      this.#running = true
    } catch (error) {
      this.#end()
      this.#forget()
      this.#report(`not started: ${(error as Error).message}`, Level.Warn)
    }
  }

  #exited(generation: number, code: number | null, signal: number | null): void {
    this.#running = false
    this.#end()
    if (generation !== this.#generation) return
    const why = signal === null ? `exit ${code}` : `signal ${signal}`
    if (this.#policy(code, signal) === 'end') {
      this.#generation++
      this.#forget()
      this.#report(`ended (${why})`)
      return this.#over()
    }
    const now = Date.now()
    this.#crashes = [...this.#crashes.filter((time) => now - time < AppBackend.CRASH_WINDOW_MS), now]
    if (this.#crashes.length > AppBackend.RESTARTS) {
      this.#forget()
      this.#report(`stopped ${this.#crashes.length} times in a minute (${why}); not started again until the app reloads`, Level.Warn)
      return
    }
    this.#report(`stopped (${why}); starting it again`, Level.Warn)
    setTimeout(() => {
      if (generation === this.#generation && !this.#running) this.#spawn(generation)
    }, AppBackend.RESTART_MS)
  }
}

type Shared = { backend: AppBackend; users: number; restarting: Promise<void> | null; readonly host: BackendHost | null; readonly self: boolean }

export class SharedBackend implements BackendHandle {
  static readonly #shared = new Map<string, Shared>()
  readonly keepsOnReload: boolean = true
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
    const self = found.app.backend?.lifetime === 'self'
    const policy: ExitPolicy = () => (self ? 'end' : 'restart')
    const over = () => {
      if (SharedBackend.#shared.get(id) === entry) SharedBackend.#shared.delete(id)
      entry.host?.ended?.()
    }
    const entry: Shared = { backend: new AppBackend(found, host, policy, over), users: 1, restarting: null, host, self }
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
    SharedBackend.#shared.delete(this.#id)
    await entry.backend.close()
    if (entry.self) entry.host?.ended?.()
  }
}
