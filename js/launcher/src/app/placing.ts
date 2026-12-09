import type { AppManifest } from '@acde/api/manifest'
import { PageSource } from '../../../page/src/page'
import { badRequest, forbidden, notFound } from '../local/link'
import type { ShellEvent } from './events'
import type { LauncherShell } from '../shell'

export interface Placing {
  readonly size: readonly [number, number] | null
  readonly parent: number | null
  readonly modal: boolean
  readonly hidden?: boolean
  readonly path?: string
}

export interface PlacingCaller {
  readonly desktop: boolean
  readonly app: string | null
}

export type Rect = readonly [number, number, number, number]

export const UNPLACED: Placing = { size: null, parent: null, modal: false }

export function placingOf(
  caller: PlacingCaller, options: Record<string, unknown> | undefined, target: string, ownerOf: (window: number) => string | null | undefined,
): Placing {
  const size = options?.['size']
  const sized = Array.isArray(size) && size.length === 2 && size.every((n) => Number.isInteger(n) && n > 0) ? ([size[0], size[1]] as const) : null
  if (size !== undefined && sized === null) throw badRequest('options.size is [width, height] in whole logical pixels')
  const hidden = options?.['hidden']
  if (hidden !== undefined && typeof hidden !== 'boolean') throw badRequest('options.hidden is true or false')
  if (hidden === true && !caller.desktop && caller.app !== target) throw forbidden('only the desktop or the app itself opens a window hidden')
  const shown = hidden === undefined ? {} : { hidden }
  const parent = options?.['parent']
  if (parent === undefined || parent === null) return { size: sized, parent: null, modal: false, ...shown }
  if (typeof parent !== 'number' || !Number.isInteger(parent)) throw badRequest('options.parent is a window number')
  const owner = ownerOf(parent)
  if (owner === undefined) throw notFound(`no window ${parent}`)
  if (!caller.desktop && owner !== caller.app) throw forbidden(`window ${parent} is not one of ${caller.app ?? 'this caller'}'s`)
  return { size: sized, parent, modal: options?.['modal'] === true, ...shown }
}

export function pagePath(caller: PlacingCaller, app: AppManifest, given: unknown): string | null {
  if (given === undefined || given === null) return null
  if (caller.desktop || caller.app !== app.id) throw forbidden('only an app opens a window of its own at a page (options.path)')
  if (!PageSource.isHtml(app.entry)) throw badRequest(`options.path: ${app.id}'s entry is not an HTML page`)
  if (typeof given !== 'string' || given.includes('#') || PageSource.ownPage(given) === null) {
    throw badRequest("options.path is a page of the app's own origin: /…, no fragment")
  }
  return given
}

export function ownWindowPath(app: AppManifest, url: unknown): string {
  const origin = `${PageSource.ORIGIN}/`
  if (typeof url !== 'string' || !url.startsWith(origin)) throw badRequest(`window.open: ${String(url)} is not a page of the app's origin (${PageSource.ORIGIN})`)
  if (!PageSource.isHtml(app.entry)) throw badRequest(`window.open: ${app.id}'s entry is not an HTML page`)
  const path = url.slice(PageSource.ORIGIN.length)
  if (PageSource.ownPage(path) === null) throw badRequest(`window.open: ${url} is not a page of the app's origin`)
  return path
}

export class WindowPlaces {
  readonly #rects = new Map<number, Rect>()

  take(event: ShellEvent, shell: Pick<LauncherShell, 'windows'>): boolean {
    if ((event.type !== 'windowgone' && event.type !== 'windowgeometry') || typeof event.window !== 'number') return false
    const { x, y, width, height } = event as { x?: unknown; y?: unknown; width?: unknown; height?: unknown }
    const rect = [x, y, width, height]
    const normal = event.type === 'windowgone' || shell.windows().find((r) => (r.window ?? r.id) === event.window)?.state === 'normal'
    if (normal && rect.every((n) => typeof n === 'number' && Number.isFinite(n))) this.#rects.set(event.window, rect as unknown as Rect)
    return event.type === 'windowgone'
  }

  rect(window: number): Rect | undefined {
    return window === 0 ? undefined : this.#rects.get(window)
  }

  forget(window: number): void {
    this.#rects.delete(window)
  }
}
