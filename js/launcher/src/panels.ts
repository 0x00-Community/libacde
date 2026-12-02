import type { AnchorWire } from '../../page/src/pinanchor'
import type { ShellEvent } from './app/events'
import { refused, unsupported } from './app/calls'
import type { ShellWindow } from './dev/inspect'
import type { LauncherShell } from './shell'

export type Rect = [number, number, number, number]

export function rect(value: unknown): Rect {
  const v = Array.isArray(value) ? value.map((n) => Math.round(Number(n) || 0)) : []
  return [v[0] ?? 0, v[1] ?? 0, v[2] ?? 0, v[3] ?? 0]
}

interface Entry {
  readonly rect: Rect
  readonly hidden: boolean
  readonly placed: Rect | null
}

export class DesktopPanels {
  readonly #shell: LauncherShell
  readonly #entries = new Map<number, Entry>()

  constructor(shell: LauncherShell) {
    this.#shell = shell
  }

  has(id: number): boolean {
    return this.#entries.has(id)
  }

  rows(): ShellWindow[] {
    return [...this.#entries].map(([id, { rect, placed, hidden }]) => {
      const [x, y, width, height] = placed ?? rect
      return { id, window: id, canvas: 0, mode: 'pinned', x, y, width, height, z: 0, focus: false, hidden, ...(placed && { asked: rect }) }
    })
  }

  over(rows: readonly ShellWindow[]): ShellWindow[] {
    return rows.map((row) => {
      const entry = this.#entries.get(row.window ?? row.id)
      if (!entry?.placed) return row
      const [x, y, width, height] = entry.placed
      return { ...row, x, y, width, height, asked: entry.rect }
    })
  }

  placed(event: ShellEvent): boolean {
    if (event.type !== 'panelplaced') return false
    const id = Number(event.window)
    const entry = this.#entries.get(id)
    if (entry) this.#entries.set(id, { ...entry, placed: rect([event['x'], event['y'], event['width'], event['height']]) })
    return true
  }

  call(method: string, args: unknown[]): unknown {
    const id = Number(args[0])
    switch (method) {
      case 'open': {
        const at = rect(args[0])
        const anchor = args[1] as AnchorWire | undefined
        if (anchor && !this.#shell.anchors) throw unsupported('panel', 'open with an anchor')
        const grant = this.#shell.grant({ mode: 'pinned', rect: at, ...(anchor && { anchor: { ...anchor, visible: rect(anchor.visible) } }) })
        this.#entries.set(grant.window, { rect: at, hidden: false, placed: null })
        return grant
      }
      case 'place': {
        const entry = this.#mine(id)
        const at = rect(args[1])
        const [x, y, width, height] = at
        const hidden = width <= 0 || height <= 0
        this.#entries.set(id, { ...entry, rect: hidden ? entry.rect : at, hidden })
        if (hidden) return this.#shell.hide(id, true)
        this.#shell.place(id, x, y, width, height)
        return this.#shell.hide(id, false)
      }
      case 'anchor': {
        this.#mine(id)
        const anchor = args[1] as AnchorWire
        if (!this.#shell.reanchor) throw unsupported('panel', method)
        return this.#shell.reanchor(id, { ...anchor, visible: rect(anchor.visible) })
      }
      case 'close':
        if (this.#entries.delete(id)) this.#shell.release?.(id)
        return undefined
    }
    throw unsupported('panel', method)
  }

  #mine(id: number): Entry {
    const entry = this.#entries.get(id)
    if (!entry) throw refused(`panel ${id} is not this desktop's`)
    return entry
  }
}
