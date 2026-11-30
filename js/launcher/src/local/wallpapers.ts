import { isAbsolute, join } from '../../../page/src/sys/path'
import { badRequest, forbidden, notFound, refusal } from './link'

export const WALLPAPER_PREFIX = 'wallpaper-'
const OUTPUT_BYTES = 64
const WALL_OUTPUT_BYTES = 128
const AREAS_MAX = 32
const IMAGE_TAKES = 'backend.setWallImage takes {output, path, areas?}: path is null for no picture, areas is {<name>: [x, y, w, h]} in 0 to 1'
const ID = /^[a-z0-9-]+$/
const SYSTEM_DATA = ['/usr/share', '/usr/lib'] as const

export type Ink = 'dark' | 'light' | null
export type WallTone = 'light' | 'dark' | null

export interface WallpaperPage {
  close(): void
  visible(on: boolean): void
}

export interface WallpaperAsk {
  readonly output: string
  readonly id: string
  readonly dir: string
  readonly entry: string
  readonly data: unknown
  readonly media: string | null
}

export interface WallpaperFiles {
  realpath(path: string): string | null
  isDirectory(path: string): boolean
  isFile(path: string): boolean
}

export interface WallpaperDeps {
  readonly outputs: () => readonly string[]
  readonly files: WallpaperFiles
  readonly home: string
  readonly trusted: () => readonly string[]
  readonly start: (ask: WallpaperAsk, ready: () => void, ended: () => void) => WallpaperPage
  readonly inks: (path: string, areas: Readonly<Record<string, readonly number[]>>) => Promise<Readonly<Record<string, Ink>>>
  readonly toned: (output: string, tone: WallTone) => void
  readonly tell: (event: { readonly type: 'wallpaper'; readonly output: string; readonly state: 'shown' | 'gone'; readonly reason?: string }) => void
}

interface Shown {
  readonly page: WallpaperPage
  ready: boolean
  closing: boolean
}

const utf8Bytes = (text: string): number => {
  let bytes = 0
  for (const char of text) {
    const code = char.codePointAt(0)!
    bytes += code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4
  }
  return bytes
}

const objectOf = (given: unknown, takes: string): Record<string, unknown> => {
  if (typeof given !== 'object' || given === null || Array.isArray(given)) throw badRequest(takes)
  return given as Record<string, unknown>
}

export const wallpaperId = (output: string): string => `${WALLPAPER_PREFIX}${output.toLowerCase().replace(/[^a-z0-9]/g, '-')}`

const inside = (path: string, folder: string): boolean => path.startsWith(join(folder, '/'))

export class LocalWallpapers {
  readonly #shown = new Map<string, Shown>()
  readonly #paused = new Map<string, boolean>()

  constructor(readonly deps: WallpaperDeps) {}

  #output(given: Record<string, unknown>, call: string): string {
    const output = given['output']
    if (typeof output !== 'string' || !output || utf8Bytes(output) > OUTPUT_BYTES || /\p{Cc}/u.test(output)) {
      throw badRequest(`backend.${call}: output is a screen name (acde:display's displays[].id), 1 to ${OUTPUT_BYTES} bytes`)
    }
    return output
  }

  open(given: unknown): null {
    const asked = objectOf(given, 'backend.openWallpaper takes {output, dir, entry, data?, media?}')
    const output = this.#output(asked, 'openWallpaper')
    if (!this.deps.outputs().includes(output)) throw notFound(`backend.openWallpaper: no screen ${output} here (the host window is ${this.deps.outputs().join(', ') || 'not open'})`)
    const { files } = this.deps
    const dir = typeof asked['dir'] === 'string' && isAbsolute(asked['dir']) ? files.realpath(asked['dir']) : null
    if (dir === null || !files.isDirectory(dir)) throw badRequest('backend.openWallpaper: dir is the absolute path of a folder')
    const entry = asked['entry']
    const parts = typeof entry === 'string' ? entry.split('/') : []
    if (typeof entry !== 'string' || !entry || isAbsolute(entry) || parts.some((p) => p === '..' || p === '.' || p === '') || !files.isFile(join(dir, entry))) {
      throw badRequest('backend.openWallpaper: entry is the relative path of a file in dir (no .., not absolute)')
    }
    const media = this.#media(asked['media'], dir)
    const id = wallpaperId(output)
    if (!ID.test(id)) throw badRequest(`backend.openWallpaper: ${output} makes no page name`)
    this.#replace(output, 'replaced')
    const ask: WallpaperAsk = { output, id, dir, entry, data: asked['data'] ?? null, media }
    let shown: Shown | null = null
    const page = this.deps.start(ask, () => shown && this.#ready(output, shown), () => shown && this.#ended(output, shown))
    shown = { page, ready: false, closing: false }
    this.#shown.set(output, shown)
    return null
  }

  close(given: unknown): null {
    const output = this.#output(objectOf(given, 'backend.closeWallpaper takes {output}'), 'closeWallpaper')
    if (!this.#shown.has(output)) throw notFound(`backend.closeWallpaper: no wallpaper on ${output}`)
    this.#paused.delete(output)
    this.#replace(output, 'closed')
    return null
  }

  pause(given: unknown): null {
    const asked = objectOf(given, 'backend.pauseWallpaper takes {output, paused}')
    const output = this.#output(asked, 'pauseWallpaper')
    if (typeof asked['paused'] !== 'boolean') throw badRequest('backend.pauseWallpaper: paused is true or false')
    const shown = this.#shown.get(output)
    if (!shown) throw notFound(`backend.pauseWallpaper: no wallpaper page on ${output}`)
    const paused = asked['paused']
    if (this.#paused.get(output) === paused) return null
    this.#paused.set(output, paused)
    if (shown.ready) shown.page.visible(!paused)
    return null
  }

  async image(given: unknown): Promise<{ tone: WallTone; areas: Record<string, WallTone> }> {
    const asked = objectOf(given, IMAGE_TAKES)
    const output = asked['output']
    if (typeof output !== 'string' || !output || utf8Bytes(output) > WALL_OUTPUT_BYTES) throw badRequest(IMAGE_TAKES)
    const path = asked['path']
    if (path === null) {
      this.deps.toned(output, null)
      return { tone: null, areas: {} }
    }
    if (typeof path !== 'string' || !isAbsolute(path) || !this.deps.files.isFile(path)) {
      throw badRequest('backend.setWallImage: path is null or the absolute path of a png or jpeg file')
    }
    const areas = LocalWallpapers.#areas(asked['areas'])
    const read = await this.deps.inks(path, areas)
    const toneOf = (ink: Ink | undefined): WallTone => (ink === 'dark' ? 'light' : ink === 'light' ? 'dark' : null)
    const tone = toneOf(read[''])
    this.deps.toned(output, tone)
    return { tone, areas: Object.fromEntries(Object.keys(areas).map((name) => [name, toneOf(read[name])])) }
  }

  static #areas(given: unknown): Record<string, readonly number[]> {
    if (given === undefined || given === null) return {}
    if (typeof given !== 'object' || Array.isArray(given) || Object.keys(given).length > AREAS_MAX) throw badRequest(IMAGE_TAKES)
    const areas: Record<string, readonly number[]> = {}
    for (const [name, area] of Object.entries(given)) {
      if (!name) throw badRequest(IMAGE_TAKES)
      const [x, y, w, h] = Array.isArray(area) && area.length === 4 && area.every((n) => typeof n === 'number' && Number.isFinite(n)) ? area as number[] : []
      if (x === undefined || y === undefined || w === undefined || h === undefined || x < 0 || y < 0 || w <= 0 || h <= 0 || x + w > 1 + 1e-9 || y + h > 1 + 1e-9) {
        throw badRequest(`backend.setWallImage: areas.${name} is [x, y, w, h] inside 0 to 1, w and h above 0`)
      }
      areas[name] = [x, y, w, h]
    }
    return areas
  }

  window(given: unknown): never {
    const output = this.#output(objectOf(given, 'backend.setWallpaperWindow takes {output, window, pointer?}'), 'setWallpaperWindow')
    throw refusal(503, 'unavailable', `backend.setWallpaperWindow: ${output} is the host window, which cannot take another program's window as its wallpaper`)
  }

  closeAll(): void {
    for (const output of [...this.#shown.keys()]) this.#replace(output, null)
  }

  #media(given: unknown, dir: string): string | null {
    if (given === undefined || given === null) return null
    if (typeof given !== 'string' || !isAbsolute(given)) throw badRequest('backend.openWallpaper: media is the absolute path of a file or folder')
    const trusted = this.deps.trusted()
    if (!trusted.some((folder) => dir === folder || inside(dir, folder))) {
      throw forbidden('backend.openWallpaper: media is lent only to pages of the desktop package')
    }
    const { files } = this.deps
    const home = files.realpath(this.deps.home) ?? this.deps.home
    const real = files.realpath(given)
    if (real === null) throw badRequest(`backend.openWallpaper: media ${given} does not exist`)
    const folder = files.isDirectory(real) ? real : real.slice(0, real.lastIndexOf('/')) || '/'
    const underHome = inside(folder, home) && !folder.slice(home.length + 1).split('/').some((part) => part.startsWith('.'))
    // The desktop package's own pictures wherever it is installed: inside an app bundle in
    // /Applications, or under ~/.local/share, which the hidden-folder rule above would refuse.
    const ownPackage = trusted.some((pkg) => folder === pkg || inside(folder, pkg))
    if (!underHome && !ownPackage && !SYSTEM_DATA.some((system) => inside(folder, system))) {
      throw forbidden('backend.openWallpaper: media is lent only from the desktop package, inside the home folder (no hidden folders) or /usr/share, /usr/lib')
    }
    return folder
  }

  #replace(output: string, reason: 'replaced' | 'closed' | null): void {
    const shown = this.#shown.get(output)
    if (!shown) return
    this.#shown.delete(output)
    shown.closing = true
    if (reason) this.deps.tell({ type: 'wallpaper', output, state: 'gone', reason })
    shown.page.close()
  }

  #ready(output: string, shown: Shown): void {
    if (this.#shown.get(output) !== shown || shown.ready) return
    shown.ready = true
    if (this.#paused.get(output)) shown.page.visible(false)
    this.deps.tell({ type: 'wallpaper', output, state: 'shown' })
  }

  #ended(output: string, shown: Shown): void {
    if (shown.closing || this.#shown.get(output) !== shown) return
    this.#shown.delete(output)
    this.deps.tell({ type: 'wallpaper', output, state: 'gone', reason: 'closed' })
  }
}
