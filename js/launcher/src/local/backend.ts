// The desktop backend on hosts without systemd (libacde-next #59): acdes starts it as a systemd unit and hands
// connections over with SCM_RIGHTS; acdev dev's local session runs the manifest's `backend.program` under Bun instead
// and carries the same calls and connections over the child's stdin / stdout, one JSON object per line:
//
//   backend -> session  {type: 'call', id, service, method, args}      the backend's calls (backend.serve, ...)
//                       {type: 'data', conn, data}                     bytes (base64) on connection `conn`
//                       {type: 'end', conn}                            the backend closed `conn`
//   session -> backend  {type: 'answer', id, ok} | {type: 'answer', id, error: {status, code, message}}
//                       {type: 'event', event}                         as the manager pushes them; a `connection`
//                                                                      event carries `conn` where acdes passes a fd
//                       {type: 'data', conn, data} / {type: 'end', conn}
//
// Nothing listens on a port or socket: only this process holds the pipes, and a connection's role comes from the
// manifest grant of the service that asked, never from the caller. The backend's life is tied to the pipe: when this
// process ends its stdin closes and it is expected to exit; when it exits, every connection ends and services see
// `up: false` until a new one has called backend.serve.
import type { DesktopBackendProgram } from '@acde/api'
import type { BackendLink } from '../manager/manager'
import { rmSync, stat } from '../../../page/src/sys/fs'
import { sys } from '../../../page/src/sys/natives'
import { ownRuntimeDir } from '../../../page/src/sys/os'
import { dirname, join } from '../../../page/src/sys/path'
import { endGroup, process } from '../../../page/src/sys/process'
import { settings, type RuntimeSettings } from '../../../page/src/sys/settings'
import { BackendPlace } from '../backend/backend'
import { refusal, unsupported } from './link'

/** what a desktop's backend is told about the one that asks for a connection (acdes: `peer` of the connection event) */
export type BackendPeer =
  | { readonly kind: 'service'; readonly desktop: string; readonly package: string; readonly name: string; readonly pid: number }
  | { readonly kind: 'window'; readonly id: string; readonly instance: number; readonly pid: number }

/** starts and stops the backend process; the default runs it through the runtime's `sys().spawn` */
export interface BackendProcesses {
  spawn(argv: readonly string[], env: Record<string, string>, cwd: string, onExit: (code: number | null, signal: number | null) => void, onLine: (line: string) => void): number
  write(pid: number, line: string): boolean
  close(pid: number): void
  end(pid: number, ms: number): Promise<boolean>
}

export const systemProcesses: BackendProcesses = {
  spawn(argv, env, cwd, onExit, onLine) {
    const spawn = sys().spawn
    if (!spawn) throw new Error('this runtime cannot start processes')
    return spawn(argv, { cwd, env, prefix: '[desktop backend] ', stdin: true }, onExit, onLine)
  },
  write: (pid, line) => sys().write?.(pid, line) ?? false,
  close: (pid) => sys().endInput?.(pid),
  end: (pid, ms) => endGroup(pid, ms),
}

export interface DesktopBackendTarget {
  /** the desktop package's folder, which `program.entry` is inside */
  readonly dir: string
  readonly program: DesktopBackendProgram | null
}

export interface DesktopBackendOptions {
  /** read again at every start, so a development reload picks up a changed manifest */
  readonly target: () => DesktopBackendTarget
  /** `up` changed: tell the services that have a backend role */
  readonly changed: (up: boolean) => void
  readonly log: (line: string) => void
  readonly processes?: BackendProcesses
  readonly env?: Readonly<Record<string, string | undefined>>
  readonly settings?: Pick<RuntimeSettings, 'dev' | 'storage'>
  readonly bun?: () => string | null
  /** the runtime folder to give it when the session has no XDG_RUNTIME_DIR (tests) */
  readonly runtimeDir?: () => string
  readonly calls?: ReadonlyMap<string, (args: readonly unknown[]) => unknown>
}

const START_MS = 1000
const MOST_MS = 30_000
const STEADY_MS = 60_000
const STOP_MS = 3000
const LOUD_AFTER = 4
/** the variables a backend gets from the session, as a systemd unit gets a clean environment (`loadUserEnv`-style user
 * settings are the backend's own business) */
export const BACKEND_ENV = ['HOME', 'USER', 'LOGNAME', 'SHELL', 'PATH', 'LANG', 'LANGUAGE', 'LC_ALL', 'LC_CTYPE', 'LC_MESSAGES', 'TZ', 'TMPDIR',
  'XDG_RUNTIME_DIR', 'XDG_DATA_HOME', 'XDG_CONFIG_HOME', 'XDG_STATE_HOME', 'XDG_CACHE_HOME', 'XDG_DATA_DIRS', 'XDG_CONFIG_DIRS'] as const
/** where a backend gets its XDG_RUNTIME_DIR when the session has none (macOS): `<ownRuntimeDir>/<session pid>/@b`, like
 * the /run/user/<uid> systemd gives the unit, but one per session, so two sessions' backends never take each other's
 * sockets. Short because the backend's socket paths below it must stay under the 104 bytes of sun_path with macOS'
 * long $TMPDIR; `@` keeps it apart from the app backends' folders, which are named by app id */
export const RUNTIME_FOLDER = '@b'
/** what tells the backend to take its manager link from stdin / stdout */
export const STDIO_CHANNEL = { ACDE_MANAGER: 'stdio' } as const

export function toBase64(bytes: Uint8Array): string {
  let binary = ''
  for (let at = 0; at < bytes.length; at += 0x8000) binary += String.fromCharCode(...bytes.subarray(at, at + 0x8000))
  return globalThis.btoa(binary)
}

export function fromBase64(text: string): Uint8Array {
  const binary = globalThis.atob(text)
  const bytes = new Uint8Array(binary.length)
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i)
  return bytes
}

type Frame = Record<string, unknown>

/** one connection from a service to the backend, as `ctx.backend.connect()` gives it (acdes: `BackendConnection`) */
class HostConnection implements BackendLink {
  readonly #send: (frame: Frame) => boolean
  readonly #forget: () => void
  #data: ((chunk: Uint8Array) => void) | null = null
  #closed: (() => void) | null = null
  readonly #early: Uint8Array[] = []
  #over = false

  constructor(readonly conn: number, readonly role: string, readonly peer: number, send: (frame: Frame) => boolean, forget: () => void) {
    this.#send = send
    this.#forget = forget
  }

  write(data: string | Uint8Array): void {
    if (this.#over) throw Object.assign(new Error('the backend connection is closed'), { code: 'closed' })
    const bytes = typeof data === 'string' ? new globalThis.TextEncoder().encode(data) : data
    if (!this.#send({ type: 'data', conn: this.conn, data: toBase64(bytes) })) {
      this.#end()
      throw Object.assign(new Error('the backend is gone'), { code: 'closed' })
    }
  }

  onData(handler: (chunk: Uint8Array) => void): void {
    this.#data = handler
    for (const chunk of this.#early.splice(0)) handler(chunk)
  }

  onClose(handler: () => void): void {
    if (this.#over) return handler()
    this.#closed = handler
  }

  close(): void {
    if (this.#over) return
    this.#send({ type: 'end', conn: this.conn })
    this.#end()
  }

  /** bytes from the backend */
  deliver(chunk: Uint8Array): void {
    if (this.#over) return
    if (this.#data) this.#data(chunk)
    else this.#early.push(chunk)
  }

  /** the backend closed it, or the backend is gone */
  ended(): void {
    this.#end()
  }

  #end(): void {
    if (this.#over) return
    this.#over = true
    this.#early.length = 0
    this.#forget()
    const closed = this.#closed
    this.#closed = null
    this.#data = null
    closed?.()
  }
}

/** the desktop backend of a local session: runs `program`, answers its manager calls, carries its connections */
export class DesktopBackend {
  readonly #options: DesktopBackendOptions
  readonly #processes: BackendProcesses
  readonly #connections = new Map<number, HostConnection>()
  #pid: number | null = null
  #generation = 0
  #served = false
  #up = false
  /** the session wants it running (between start and stop) */
  #wanted = false
  #nextConn = 1
  #failures = 0
  #startedAt = 0
  #retry: ReturnType<typeof setTimeout> | null = null
  #mtime = 0
  /** the runtime folder this session made for it, removed when it ends */
  #ownRuntime: string | null = null
  #ended: Promise<void> = Promise.resolve()
  #end: () => void = () => {}
  #leftovers: Promise<void> = Promise.resolve()

  constructor(options: DesktopBackendOptions) {
    this.#options = options
    this.#processes = options.processes ?? systemProcesses
  }

  get up(): boolean {
    return this.#up
  }

  /** whether this desktop's backend can run here at all (it names a program) */
  get runs(): boolean {
    return this.#options.target().program !== null
  }

  start(): void {
    if (!this.runs || this.#wanted) return
    this.#wanted = true
    this.#failures = 0
    this.#spawn()
  }

  /** stops it (closing its stdin first, so it can end on its own) and waits until it and its process group have ended */
  async stop(): Promise<void> {
    this.#wanted = false
    if (this.#retry) clearTimeout(this.#retry)
    this.#retry = null
    const pid = this.#pid
    if (pid === null) return this.#leftovers
    this.#processes.close(pid)
    let grace: ReturnType<typeof setTimeout> | undefined
    await Promise.race([this.#ended, new Promise((later) => (grace = setTimeout(later, STOP_MS)))])
    clearTimeout(grace)
    const [ended] = await Promise.all([this.#processes.end(pid, STOP_MS), this.#ended])
    this.#outlived(pid, ended)
  }

  #outlived(pid: number, ended: boolean): void {
    if (!ended) this.#options.log(`desktop backend: processes of its group (${pid}) outlived SIGKILL`)
  }

  /** a development reload: starts it again when its program changed on disk, or when it is not running */
  async reload(): Promise<void> {
    if (!this.runs || !this.#wanted) return
    const entry = this.#entry()
    const now = typeof entry === 'string' ? (stat(entry)?.mtimeMs ?? 0) : 0
    if (this.#pid !== null && now === this.#mtime) return
    await this.stop()
    this.start()
  }

  /** a connection for a service with a backend role (acdes: `backend.connect()`) */
  connect(role: string, peer: BackendPeer, owner: number): Promise<BackendLink> {
    if (!this.runs) {
      const why = 'this desktop names no backend.program, so its backend runs only where acdes starts it (systemd)'
      return Promise.reject(refusal(501, 'unsupported', why))
    }
    if (!this.#up) return Promise.reject(refusal(503, 'service_not_running', 'the desktop backend is not running; wait for backend.up'))
    const conn = this.#nextConn++
    const connection = new HostConnection(conn, role, owner, (frame) => this.#send(frame), () => this.#connections.delete(conn))
    this.#connections.set(conn, connection)
    if (!this.#send({ type: 'event', event: { type: 'connection', role, peer, conn } })) {
      connection.ended()
      return Promise.reject(refusal(503, 'service_not_running', 'the desktop backend is not running; wait for backend.up'))
    }
    return Promise.resolve(connection)
  }

  tell(event: Record<string, unknown> & { readonly type: string }): void {
    if (this.#up) this.#send({ type: 'event', event })
  }

  /** a service ended: its connections end with it, as its socket would close */
  forget(owner: number): void {
    for (const connection of [...this.#connections.values()]) if (connection.peer === owner) connection.close()
  }

  #entry(): string | Error {
    const { dir, program } = this.#options.target()
    const realpath = (path: string) => {
      try {
        return sys().realpath(path)
      } catch {
        return null
      }
    }
    const root = realpath(dir)
    const entry = realpath(join(dir, program!.entry))
    if (root === null || entry === null) return new Error(`no backend.program.entry ${program!.entry} in ${dir} (is the package built?)`)
    if (!entry.startsWith(`${root.replace(/\/+$/, '')}/`)) return new Error(`backend.program.entry ${program!.entry} leads out of the package (${entry})`)
    return entry
  }

  #env(): Record<string, string> {
    const given = this.#options.env ?? process.env
    const env: Record<string, string> = {}
    for (const key of BACKEND_ENV) {
      const value = given[key]
      if (value) env[key] = value
    }
    const { dev, storage } = this.#options.settings ?? settings()
    if (storage) env['ACDE_STORAGE'] = storage
    if (dev) env['ACDE_DEV'] = dev
    // with one, keep it: user services the backend may use (D-Bus) are found through it
    if (!env['XDG_RUNTIME_DIR']) env['XDG_RUNTIME_DIR'] = this.#runtime()
    return { ...env, ...sys().proxyEnv?.(), ...STDIO_CHANNEL }
  }

  #dropRuntime(): void {
    const dir = this.#ownRuntime
    this.#ownRuntime = null
    if (!dir) return
    try {
      rmSync(dir, { recursive: true, force: true })
    } catch (error) {
      return this.#options.log(`desktop backend: its runtime folder ${dir} stays: ${(error as Error).message}`)
    }
    if (this.#options.runtimeDir) return
    try {
      // the session's own folder too, unless an app backend of this session still has its folder in it
      rmSync(dirname(dir))
    } catch {
      return
    }
  }

  #runtime(): string {
    const given = this.#options.runtimeDir
    const root = given ? null : ownRuntimeDir()
    const levels = root === null ? [given!()] : [root, join(root, String(process.pid)), BackendPlace.socketDir(RUNTIME_FOLDER)]
    // the backend's sockets go in here: every level must be this user's own private folder (without $TMPDIR the root is
    // under /tmp, where another user could have made it first, or a link to theirs). The native checks the opened folder
    const privateDir = sys().privateDir
    if (!privateDir) throw new Error('this runtime cannot make a private runtime folder')
    for (const dir of levels) {
      try {
        privateDir(dir)
      } catch (error) {
        throw new Error(`its runtime folder ${dir} is not a private folder of this user (a link, another user's, or not a folder), so its sockets cannot go there: ${(error as Error).message}`)
      }
      // folders of sessions that are gone (killed before they could clean up) go, once the root is known to be ours
      if (dir === root) BackendPlace.sweep()
    }
    const dir = levels.at(-1)!
    this.#ownRuntime = dir
    return dir
  }

  #spawn(): void {
    if (process.platform === 'win32') {
      // the package check, the process group and the stop below are written for unix hosts; Windows is not done yet
      return this.#options.log('desktop backend not started: running backend.program on Windows is not supported yet')
    }
    const entry = this.#entry()
    const bun = (this.#options.bun ?? (() => BackendPlace.which(BackendPlace.env('PATH'), 'bun')))()
    const missing = entry instanceof Error ? entry.message : bun === null ? 'bun is not on PATH (the desktop backend runs under Bun)' : null
    if (missing) {
      // nothing to retry until the package or PATH changes: a development reload starts it again
      return this.#options.log(`desktop backend not started: ${missing}`)
    }
    const generation = ++this.#generation
    const argv = [bun!, '--no-install', entry as string, ...(this.#options.target().program?.args ?? [])]
    this.#ended = new Promise((done) => (this.#end = done))
    this.#served = false
    this.#mtime = stat(entry as string)?.mtimeMs ?? 0
    try {
      this.#pid = this.#processes.spawn(argv, this.#env(), this.#options.target().dir, (code, signal) => this.#exited(generation, code, signal), (line) => {
        if (generation === this.#generation) this.#line(line)
      })
    } catch (error) {
      this.#end()
      return this.#options.log(`desktop backend not started: ${(error as Error).message}`)
    }
    this.#startedAt = Date.now()
    this.#options.log(`desktop backend started (pid ${this.#pid}): ${argv.join(' ')}`)
  }

  #exited(generation: number, code: number | null, signal: number | null): void {
    if (generation !== this.#generation) return
    const pid = this.#pid
    this.#pid = null
    this.#dropRuntime()
    this.#served = false
    this.#setUp(false)
    for (const connection of [...this.#connections.values()]) connection.ended()
    this.#end()
    const why = signal === null ? `exit ${code}` : `signal ${signal}`
    if (!this.#wanted) return this.#options.log(`desktop backend stopped (${why})`)
    this.#leftovers = pid === null ? Promise.resolve() : this.#processes.end(pid, STOP_MS).then((ended) => this.#outlived(pid, ended))
    if (Date.now() - this.#startedAt >= STEADY_MS) this.#failures = 0
    const wait = Math.min(START_MS * 2 ** this.#failures, MOST_MS)
    this.#failures++
    const loud = this.#failures >= LOUD_AFTER ? ', it keeps ending' : ''
    this.#options.log(`desktop backend ended (${why}${loud}); starting it again in ${wait} ms`)
    this.#retry = setTimeout(() => {
      this.#retry = null
      void this.#leftovers.then(() => {
        if (this.#wanted && this.#pid === null) this.#spawn()
      })
    }, wait)
  }

  #setUp(up: boolean): void {
    if (this.#up === up) return
    this.#up = up
    this.#options.changed(up)
  }

  #send(frame: Frame): boolean {
    const pid = this.#pid
    return pid !== null && this.#processes.write(pid, `${JSON.stringify(frame)}\n`)
  }

  #line(line: string): void {
    let frame: Frame | null = null
    try {
      const parsed: unknown = JSON.parse(line)
      if (typeof parsed === 'object' && parsed !== null && !Array.isArray(parsed)) frame = parsed as Frame
    } catch {
      frame = null
    }
    if (!frame) return this.#options.log(`desktop backend wrote a line that is not a frame on its channel: ${line.slice(0, 200)}`)
    const conn = typeof frame['conn'] === 'number' ? this.#connections.get(frame['conn']) : undefined
    switch (frame['type']) {
      case 'call':
        return this.#call(frame)
      case 'data':
        if (conn && typeof frame['data'] === 'string') conn.deliver(fromBase64(frame['data']))
        return
      case 'end':
        return conn?.ended()
      default:
        this.#options.log(`desktop backend sent an unknown frame: ${line.slice(0, 200)}`)
    }
  }

  #call(frame: Frame): void {
    const id = frame['id']
    if (typeof id !== 'number') return this.#options.log('desktop backend made a call without a number')
    const service = String(frame['service'] ?? '')
    const method = String(frame['method'] ?? '')
    const args = Array.isArray(frame['args']) ? frame['args'] : []
    const failed = (error: unknown): Frame => {
      const e = error as { status?: unknown; code?: unknown; message?: unknown }
      const status = typeof e.status === 'number' ? e.status : 500
      return { type: 'answer', id, error: { status, code: typeof e.code === 'string' ? e.code : 'internal', message: String(e.message ?? error) } }
    }
    let result: unknown
    try {
      result = this.#answer(service, method, args)
    } catch (error) {
      this.#send(failed(error))
      return
    }
    if (result instanceof Promise) {
      result.then((ok: unknown) => this.#send({ type: 'answer', id, ok: ok ?? null }), (error: unknown) => this.#send(failed(error)))
      return
    }
    this.#send({ type: 'answer', id, ok: result ?? null })
  }

  #answer(service: string, method: string, args: readonly unknown[]): unknown {
    const call = `${service}.${method}`
    if (call === 'backend.serve') {
      if (this.#served) throw refusal(409, 'serving', 'a backend is already serving this session')
      const roles = (args[0] as { roles?: unknown } | undefined)?.roles
      this.#served = true
      this.#options.log(`desktop backend serving ${Array.isArray(roles) ? roles.join(', ') : 'no roles'}`)
      this.#setUp(true)
      const dev = !!(this.#options.settings ?? settings()).dev
      return { developer: dev, dev: { packages: dev, debug: dev, relaxed: dev }, relogin: [] }
    }
    if (call === 'supervisor.connect') {
      throw refusal(503, 'unavailable', 'there is no system agent here: acdev dev runs the desktop without acdes')
    }
    if (!this.#served) throw refusal(403, 'forbidden', `${call}: call backend.serve first`)
    // no system confirmations here (acdes queues them from the system agent): nothing is ever waiting
    if (call === 'approvals.pending') return []
    if (call === 'approvals.show') throw refusal(404, 'not_found', 'no such approval: acdev dev has no system confirmations')
    const answer = this.#options.calls?.get(call)
    if (answer) return answer(args)
    throw unsupported(service, method)
  }
}
