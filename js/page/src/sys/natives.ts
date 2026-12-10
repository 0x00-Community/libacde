import type { HostNative } from '@acde/dom'
import type { StoragePlace } from '../contract'
import type { RuntimeSettings } from './settings'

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
  terminate(): void
  busyMs(): number
  cpuMs(): number
}

export interface SysNative {
  readonly argv: readonly string[]
  readonly platform: string
  readonly pid: number
  env(): Record<string, string>
  settings(): RuntimeSettings
  proxyEnv(): Record<string, string>
  exit(code: number): never
  cwd(): string
  homedir(): string
  languages(): string[]
  getuid(): number
  readFile(path: string): Uint8Array
  readText(path: string): string
  writeFile(path: string, data: string | Uint8Array): void
  exists(path: string): boolean
  stat(path: string): FileStat | null
  readDir(path: string): string[]
  mkdir(path: string, recursive?: boolean): void
  rename(from: string, to: string): void
  remove(path: string, recursive?: boolean): void
  chmod(path: string, mode: number): void
  /** makes `path` (its parent must exist) a folder only this user can use: 0700, not a link, owned by this user; throws
   * when it cannot be (unix hosts only) */
  privateDir?(path: string): void
  imageInks?(path: string, areas: Readonly<Record<string, readonly number[]>>): Promise<Readonly<Record<string, 'dark' | 'light' | null>>>
  realpath(path: string): string
  packageResources(dir: string, assets: unknown): { prefix: string; dirs: string[] }[]
  stdout(text: string): void
  stderr(text: string): void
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
  spawnBackend?(
    argv: readonly string[],
    options: { cwd?: string; env: Record<string, string>; prefix: string; app: string; mode: 'channel' | 'sockets'; preload: string },
    onExit: (code: number | null, signal: number | null) => void,
  ): number
  stopBackend?(pid: number, ms: number): boolean
  write?(pid: number, text: string): boolean
  endInput?(pid: number): void
  adoptLent?(app: string, lent: readonly Lent[], fds: readonly string[]): { readonly folders: string[]; readonly files: string[] }
  pickFolder?(app: string, title: string, writable: boolean): Promise<{ readonly name: string; readonly label: string } | null>
  pickFiles?(app: string, title: string, multiple: boolean, filters: readonly FileFilter[], startIn: string): Promise<{ readonly files: LentFile[] } | null>
  pickSave?(app: string, title: string, name: string, filters: readonly FileFilter[], startIn: string): Promise<LentFile | null>
  permitWrite?(app: string, name: string, title: string, message: string, buttons: readonly string[]): Promise<boolean>
  pickPaths?(kind: 'open' | 'save' | 'folder', title: string, multiple: boolean, filters: readonly FileFilter[], name: string): Promise<{ readonly paths: string[] } | null>
  unlendRoot?(app: string, name: string): boolean
  dialogAnswer?(token: number, answer: string): void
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
  contentType?(extension: string): string | null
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
  readonly storage: StoragePlace
}

export interface Natives {
  readonly host: HostNative
  readonly sys?: SysNative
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

export function sys(): SysNative {
  const given = natives().sys
  if (!given) throw new Error('acde-host: this page has no system natives (files, processes)')
  return given
}

export const hasSys = (): boolean => natives().sys !== undefined
