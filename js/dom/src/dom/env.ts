import type { Blob } from '../core/blob'
import { host } from '../core/host'
import type { DialogAnswer, DialogType } from '../core/observe'
import type { SessionHandoff } from './navigation'
import type { OpenedPeer } from './opened'

let documentUrl = 'http://acde.local/'

export const documentUrlWatch = { changed: (_href: string): void => {} }
export const documentBase = { url: (): string => documentUrl }

export const env = {
  get url(): string {
    return documentUrl
  },
  set url(href: string) {
    if (href === documentUrl) return
    documentUrl = href
    documentUrlWatch.changed(href)
  },
  scripting: true,
  opaqueOrigin: false,
  navigate: (_url: string, _target: string, _session?: SessionHandoff) => {},
  open: (_url: string, _noopener: boolean): OpenedPeer | null => null,
  reload: (_session?: SessionHandoff) => {},
  close: () => {},
  clipboard: null as null | ClipboardAccess,
  pointerLock: null as null | PointerLockAccess,
  alert: null as null | ((message: string) => void),
  dialog: null as null | ((kind: DialogType, message: string, value: string | null) => DialogAnswer | null),
  download: null as null | ((request: DownloadRequest) => void),
  files: null as null | FileChooser,
  notify: null as null | ((notification: { title: string; body: string; icon: string; tag: string }) => void),
  fileType: (_name: string): string => '',
}

export interface ClipboardBytes {
  readonly type: string
  readonly data: Uint8Array
}

export interface PointerLockAccess {
  lock(): void
  unlock(): void
}

export interface ClipboardAccess {
  readText(): Promise<string>
  writeText(text: string): Promise<void>
  types(): Promise<string[]>
  read(type: string): Promise<Uint8Array | null>
  write(entries: readonly ClipboardBytes[]): Promise<void>
}

interface DownloadRequest {
  readonly url: string
  readonly name: string
  readonly blob?: Blob
}

export interface PickedFile {
  readonly name: string
  readonly path: string
  readonly writable?: boolean
}

export interface FileFilter {
  readonly name: string
  readonly globs: readonly string[]
  readonly mimes: readonly string[]
}

export interface PickedEntry extends PickedFile {
  readonly kind: 'file' | 'directory' | 'other'
}

export interface FileChooser {
  open(options: {
    readonly multiple: boolean
    readonly directory: boolean
    readonly filters: readonly FileFilter[]
    readonly title?: string
    readonly startIn?: string
  }): Promise<PickedFile[] | null>
  save(options: { readonly name: string; readonly filters: readonly FileFilter[]; readonly title?: string; readonly startIn?: string }): Promise<PickedFile | null>
  permit?(file: PickedFile): Promise<boolean>
  read(file: PickedFile): Promise<{ bytes: Uint8Array; lastModified: number } | null>
  write(file: PickedFile, bytes: Uint8Array): Promise<void>
  directory(options: { readonly mode: 'read' | 'readwrite' }): Promise<PickedFile | null>
  privateDirectory(): PickedFile | null
  entries(dir: PickedFile): Promise<PickedEntry[]>
  entry(dir: PickedFile, name: string, create: 'file' | 'directory' | null): Promise<PickedEntry | null>
  remove(dir: PickedFile, name: string, recursive: boolean): Promise<boolean>
  same?(a: PickedFile, b: PickedFile, kind: 'file' | 'directory'): Promise<boolean>
  readonly ranged?: RangedFiles
}

export interface FileRange {
  readonly bytes: Uint8Array
  readonly size: number
  readonly lastModified: number
  readonly version: string
}

export interface RangedFiles {
  readonly wholeLimit: number
  readonly chunkLimit: number
  readRange(file: PickedFile, offset: number, length: number, version: string | null): Promise<FileRange | null>
  openWrite(file: PickedFile, keepExistingData: boolean): Promise<{ readonly id: string; readonly size: number }>
  writeChunk(id: string, offset: number, bytes: Uint8Array): Promise<void>
  truncateWrite(id: string, size: number): Promise<void>
  commitWrite(id: string): Promise<void>
  abortWrite(id: string): Promise<void>
}

export function resolveUrl(url: string): string {
  return host.parseUrl(url, documentBase.url())?.href ?? url
}

export const loads = {
  expected: false,
  deliver: (): void => {},
  expect(): void {
    if (loads.expected) return
    loads.expected = true
    host.setTimer(0, () => {
      loads.expected = false
      loads.deliver()
    })
  },
}

export const frames = {
  wanted: false,
  request(): void {
    if (frames.wanted) return
    frames.wanted = true
    host.requestFrame()
  },
}
