import type { HostNative } from '@acde/dom'
import type { StoragePlace } from '../contract'

export interface FileStat {
  readonly isFile: boolean
  readonly isDirectory: boolean
  readonly isSymbolicLink: boolean
  readonly size: number
  readonly mtimeMs: number
  readonly mode: number
}

export interface WebThreadHandle {
  post(message: unknown): void
  answerDialog(token: number, answer: string): void
  activate(): void
  paste(): void
  dropped(): string | null
  terminate(): void
  busyMs(): number
  cpuMs(): number
}

export interface MimeSource {
  readonly globs2: string | null
  readonly subclasses: string | null
}

export interface PageSysNative {
  readonly platform: string
  mimeDatabase(): MimeSource[]
  contentType?(extension: string): string | null
}

export interface SysNative extends PageSysNative {
  readonly argv: readonly string[]
  readonly pid: number
  env(): Record<string, string>
  cwd(): string
  homedir(): string
  getuid(): number
  readFile(path: string): Uint8Array
  readText(path: string): string
  exists(path: string): boolean
  stat(path: string): FileStat | null
  readDir(path: string): string[]
  stdout(text: string): void
  stderr(text: string): void
  proxyEnv(): Record<string, string>
  exit(code: number): never
  languages(): string[]
  writeFile(path: string, data: string | Uint8Array): void
  mkdir(path: string, recursive?: boolean): void
  rename(from: string, to: string): void
  remove(path: string, recursive?: boolean): void
  chmod(path: string, mode: number): void
  /** makes `path` (its parent must exist) a folder only this user can use: 0700, not a link, owned by this user; throws
   * when it cannot be (unix hosts only) */
  privateDir?(path: string): void
  imageInks?(path: string, areas: Readonly<Record<string, readonly number[]>>): Promise<Readonly<Record<string, 'dark' | 'light' | null>>>
  realpath(path: string): string
  kill(pid: number, signal?: string): boolean
  run(argv: readonly string[], timeoutMs?: number): { status: number | null; stdout: string; stderr: string }
  onSignal(callback: (name: 'SIGINT' | 'SIGTERM' | 'SIGHUP') => void): void
  spawn?(
    argv: readonly string[],
    options: { cwd?: string; env: Record<string, string>; prefix: string; stdin?: boolean; calls?: boolean },
    onExit: (code: number | null, signal: number | null) => void,
    onStdout?: (line: string) => void,
    onCall?: (line: string) => void,
  ): number
  answer?(pid: number, text: string, waiting: boolean): boolean
  messageBox?(box: {
    readonly type: string
    readonly title: string
    readonly message: string
    readonly detail: string
    readonly buttons: readonly string[]
    readonly defaultId: number
    readonly cancelId: number
    readonly checkboxLabel: string
    readonly checkboxChecked: boolean
  }): Promise<{ readonly response: number; readonly checkboxChecked: boolean } | null>
  startAppBackend?(
    options: { route: string; app: string; root: string; entry: string; dirs: readonly string[]; data: string; port: number; env: Record<string, string> },
    onExit: (code: number | null, signal: number | null) => void,
    onCall: (line: string) => void,
  ): void
  stopAppBackend?(route: string): void
  endAppBackend?(route: string): void
  answerAppBackend?(route: string, line: string): void
  write?(pid: number, text: string): boolean
  endInput?(pid: number): void
  adoptLent?(app: string, lent: readonly Lent[], fds: readonly string[]): { readonly folders: string[]; readonly files: string[] }
  pickFolder?(app: string, title: string, writable: boolean): Promise<{ readonly name: string; readonly label: string } | null>
  pickFiles?(app: string, title: string, multiple: boolean, filters: readonly FileFilter[]): Promise<{ readonly files: LentFile[] } | null>
  pickSave?(app: string, title: string, name: string, filters: readonly FileFilter[]): Promise<LentFile | null>
  pickPaths?(kind: 'open' | 'save' | 'folder', title: string, multiple: boolean, filters: readonly FileFilter[], name: string): Promise<{ readonly paths: string[] } | null>
  unlendRoot?(app: string, name: string): boolean
  holdStorage?(place: StoragePlace): number
  releaseStorage?(id: number): boolean
  lendPaths?(app: string, paths: readonly string[]): Omit<Lent, 'fd'>[]
  spawnWeb(
    name: string,
    init: unknown,
    heapMb: number,
    env: Record<string, string>,
    onMessage: (message: unknown) => void,
    onExit: (code: number, reason: string | null) => void,
    grants: WebGrants,
  ): WebThreadHandle
  openOffice?(): string | null
  restoreBluetooth?(): void
  startDevices?(): void
  watchRemovable?(changed: (ids: string[]) => void): string[]
  closeOffice?(): void
}

export interface Lent {
  readonly name: string
  readonly label: string
  readonly kind: 'directory' | 'file'
  readonly writable: boolean
  readonly fd: number
}

export interface LentFile {
  readonly name: string
  readonly label: string
  readonly writable: boolean
}

export interface FileFilter {
  readonly name: string
  readonly globs: readonly string[]
  readonly mimes: readonly string[]
}

export interface WebGrants {
  readonly app: string | null
  readonly fs: true | string[] | { readonly places: string[]; readonly paths: boolean } | null
  readonly terminal: boolean
  readonly network: boolean
  readonly system: boolean
  readonly processes: { readonly signal: boolean } | null
  readonly bluetooth: boolean
  readonly audio: boolean
  readonly devices: boolean
  readonly power: boolean
  readonly input: boolean
  readonly display: boolean
  readonly office: boolean
  readonly camera: boolean
  readonly microphone: boolean
  readonly idleDetection: boolean
  readonly storage: StoragePlace
}

export interface Natives {
  readonly host: HostNative
  readonly sys?: PageSysNative
  readonly native?: Readonly<Record<string, unknown>>
}

let current: Natives | null = null

export function bindNatives(natives: Natives): void {
  current = natives
}

export function natives(): Natives {
  if (!current) throw new Error('acde-host: natives used before the entry bound them')
  return current
}

export function sys(): PageSysNative {
  const given = natives().sys
  if (!given) throw new Error('acde-host: this thread is no top-level page')
  return given
}

export const hasSys = (): boolean => natives().sys !== undefined
