import { readFileSync, mkdirSync, rmSync } from '../sys/fs'
import { ownRuntimeDir } from '../sys/os'
import { join } from '../../../page/src/sys/path'

export type Route =
  | 'acknowledge'
  | 'close'
  | 'requestClose'
  | 'minimize'
  | 'reload'
  | 'requestTaken'
  | 'serveScheme'
  | 'frame'
  | 'devreload'
  | 'capabilities'
  | 'panel'
  | 'windows'
  | 'manager'
  | 'session'
  | 'lock'
  | 'title'
  | 'menus'
  | 'page'
  | 'dialog'
  | 'actions'
  | 'open'
  | 'wrapped'
  | 'unsupported'

const ACKNOWLEDGED = new Set(['window.ready', 'page.shown'])
const OPENS = new Set(['apps.open', 'window.open', 'window.opened', 'window.openUrl'])
const PAGE = new Set(['open', 'save', 'folder', 'choose', 'unlend', 'dropped', 'notify'])
const PICKERS = new Set(['open', 'save', 'folder', 'choose', 'unlend', 'dropped'])
const WRAPPED = new Set(['fs.pick', 'fs.choose', 'fs.dropped'])
const LOCAL: Readonly<Record<string, Route>> = {
  'window.close': 'close',
  'window.requestClose': 'requestClose',
  'window.minimize': 'minimize',
  'window.requestState': 'minimize',
  'window.reload': 'reload',
  'window.requestTaken': 'requestTaken',
  'window.serveScheme': 'serveScheme',
  'window.setFrame': 'frame',
  'page.devreload': 'devreload',
  'capabilities.get': 'capabilities',
  'capabilities.list': 'capabilities',
}

export interface Caller {
  readonly window: number
  readonly desktop: boolean
  readonly managed: boolean
  readonly opens?: boolean
}

export function route(service: string, method: string, args: readonly unknown[], caller: Caller): Route {
  const call = `${service}.${method}`
  const local = LOCAL[call]
  if (local) return local
  if (call === 'windows.close' && args[0] === caller.window && !caller.desktop) return 'close'
  if (caller.desktop && service === 'panel') return 'panel'
  if (caller.desktop && service === 'windows') return 'windows'
  if (service === 'page' && PICKERS.has(method)) return 'page'
  if (call === 'window.dialog') return 'dialog'
  if (WRAPPED.has(call)) return 'wrapped'
  if (caller.managed) return 'manager'
  if (caller.opens && OPENS.has(call)) return 'open'
  if (call === 'actions.event') return 'actions'
  if (service === 'session' || service === 'desktops') return 'session'
  if (service === 'lock') return 'lock'
  if (call === 'window.setTitle') return 'title'
  if (call === 'window.setMenus') return 'menus'
  if (service === 'page' && PAGE.has(method)) return 'page'
  return ACKNOWLEDGED.has(call) ? 'acknowledge' : 'unsupported'
}

export function unsupported(service: string, method: string): Error {
  return Object.assign(new Error(`acdev: ${service}.${method} is not supported in this session`), { status: 501, code: 'unsupported' })
}

export function wrapped(service: string, method: string): Error {
  return Object.assign(new Error(`acdev: ${service}.${method} is asked by the launcher, not by a page`), { status: 403, code: 'forbidden' })
}

export interface DialogManager {
  call(service: string, method: string, args: readonly unknown[]): Promise<unknown>
}

export async function askDialog(given: unknown, manager: DialogManager | null, answer: (token: number, json: string) => void): Promise<void> {
  const { token, ...asked } = (given ?? {}) as { token?: unknown; [field: string]: unknown }
  if (typeof token !== 'number') throw refused('window.dialog: no token')
  const reply = manager ? await manager.call('window', 'dialog', [asked]).catch(() => null) : null
  const { accept, text } = (reply ?? {}) as { accept?: unknown; text?: unknown }
  answer(token, JSON.stringify(typeof accept === 'boolean' ? { accept, ...(typeof text === 'string' && { text }) } : null))
}

export function asked(method: string, done: boolean | undefined, missing: string): undefined {
  if (done) return undefined
  throw Object.assign(new Error(`windows.${method}: the window system has no ${missing}, or no acompositor)`), { status: 501, code: 'unsupported' })
}

export function refused(what: string): Error {
  return Object.assign(new Error(`acdev: ${what}`), { status: 400, code: 'bad_request' })
}

export function wallpaperOf(given: unknown): { color: string; image?: string | null } {
  const { color, image } = (given ?? {}) as { color?: unknown; image?: unknown }
  if (typeof color !== 'string' || !/^#(?:[0-9a-f]{6}|[0-9a-f]{8})$/i.test(color)) {
    throw Object.assign(new Error(`acdev: windows.setWallpaper: ${String(color)} is not #rrggbb or #rrggbbaa`), { status: 400, code: 'bad_color' })
  }
  if (image !== undefined && image !== null && (typeof image !== 'string' || !image.startsWith('/'))) {
    throw refused('windows.setWallpaper: image is an absolute path or null')
  }
  return { color, ...(image !== undefined && { image }) }
}

export interface ShotSize {
  readonly width: number
  readonly height: number
}

export interface ShotData extends ShotSize {
  readonly data: Uint8Array
  readonly contentType: 'image/png'
}

let taken = 0

export function wantsData(options: unknown): options is Record<string, unknown> & { data: true } {
  return typeof options === 'object' && options !== null && (options as { data?: unknown }).data === true
}

export async function shotData(
  options: Record<string, unknown>,
  shoot: (options: Record<string, unknown>) => Promise<ShotSize>,
  dir = join(ownRuntimeDir(), 'shots'),
): Promise<ShotData> {
  const { data: _, ...rest } = options
  if (rest['path'] !== undefined && rest['path'] !== null) throw refused('windows.screenshot: data: true answers the picture itself, so path is not taken')
  mkdirSync(dir, { recursive: true, mode: 0o700 })
  const path = join(dir, `${Date.now()}-${taken++}.png`)
  try {
    const { width, height } = await shoot({ ...rest, path })
    return { data: readFileSync(path), contentType: 'image/png', width, height }
  } finally {
    rmSync(path, { force: true })
  }
}
