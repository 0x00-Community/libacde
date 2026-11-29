import type { WallTone } from '@acde/api'
import type { AppearanceChange, AppearancePortal } from '../app/appearance'
import { stat } from '../../../page/src/sys/fs'
import { isAbsolute } from '../../../page/src/sys/path'
import { badRequest } from './link'

export const GLASS = ['clear', 'medium', 'tinted'] as const

export interface AppearanceStore {
  read(): string | null
  write(text: string): void
}

export interface Chosen {
  readonly scheme: 'light' | 'dark' | null
  readonly accent: string | null
  readonly contrast: boolean | null
  readonly reducedMotion: boolean | null
  readonly glass: number | null
  readonly reducedTransparency: boolean | null
}

interface Effective {
  readonly dark: boolean
  readonly accent: string | null
  readonly glass: number
  readonly reducedTransparency: boolean
  readonly reducedMotion: boolean
}

interface System {
  dark?: boolean
  accent?: string | null
  glass?: number
  reducedTransparency?: boolean
  reducedMotion?: boolean
  wallTones?: Readonly<Record<string, WallTone>>
  primaryOutput?: string | null
}

type Opened = Awaited<ReturnType<AppearancePortal['open']>>
type Watcher = (change: AppearanceChange) => void

const NONE: Chosen = { scheme: null, accent: null, contrast: null, reducedMotion: null, glass: null, reducedTransparency: null }
const ACCENT = /^#[0-9a-fA-F]{6}$/
const NAME_MAX = 128
const CURSOR_SIZES = [8, 256] as const

function utf8Bytes(text: string): number {
  let bytes = 0
  for (const char of text) {
    const code = char.codePointAt(0)!
    bytes += code < 0x80 ? 1 : code < 0x800 ? 2 : code < 0x10000 ? 3 : 4
  }
  return bytes
}

const refused = (key: string, what: string) => badRequest(`backend.setAppearance: ${key} is ${what} or null`)

function scheme(given: unknown): Chosen['scheme'] {
  if (given === null || given === 'light' || given === 'dark') return given
  throw refused('scheme', '"light" or "dark"')
}

function accent(given: unknown): string | null {
  if (given === null) return null
  if (typeof given === 'string' && ACCENT.test(given)) return given.toLowerCase()
  throw refused('accent', 'a color #rrggbb')
}

function glass(given: unknown): number | null {
  if (given === null) return null
  const at = GLASS.indexOf(given as (typeof GLASS)[number])
  if (at < 0) throw refused('glass', `one of ${GLASS.map((g) => `"${g}"`).join(', ')}`)
  return at
}

function flag(given: unknown, key: string): boolean | null {
  if (given === null || typeof given === 'boolean') return given
  throw refused(key, 'true or false')
}

const objectOf = (given: unknown, takes: string): Record<string, unknown> => {
  if (typeof given !== 'object' || given === null || Array.isArray(given)) throw badRequest(takes)
  return given as Record<string, unknown>
}

export function mergedAppearance(now: Chosen, given: unknown): Chosen {
  const asked = objectOf(given, 'backend.setAppearance takes an object')
  const has = (key: string) => Object.hasOwn(asked, key)
  return {
    scheme: has('scheme') ? scheme(asked['scheme']) : now.scheme,
    accent: has('accent') ? accent(asked['accent']) : now.accent,
    contrast: has('contrast') ? flag(asked['contrast'], 'contrast') : now.contrast,
    reducedMotion: has('reducedMotion') ? flag(asked['reducedMotion'], 'reducedMotion') : now.reducedMotion,
    glass: has('glass') ? glass(asked['glass']) : now.glass,
    reducedTransparency: has('reducedTransparency') ? flag(asked['reducedTransparency'], 'reducedTransparency') : now.reducedTransparency,
  }
}

const TONES: readonly unknown[] = ['light', 'dark', null]

interface Saved {
  readonly chosen: Chosen
  readonly tones: Readonly<Record<string, WallTone>>
}

function savedOf(text: string | null): Saved {
  if (text === null) return { chosen: NONE, tones: {} }
  try {
    const { wallTones, ...saved } = JSON.parse(text) as Record<string, unknown>
    const tones = Object.entries(typeof wallTones === 'object' && wallTones !== null ? wallTones : {}).filter(([, tone]) => TONES.includes(tone))
    const chosen = mergedAppearance(NONE, { ...saved, glass: typeof saved['glass'] === 'string' ? saved['glass'] : null })
    return { chosen, tones: Object.fromEntries(tones) as Record<string, WallTone> }
  } catch {
    return { chosen: NONE, tones: {} }
  }
}

function jsonOf(chosen: Chosen, wallTones: Readonly<Record<string, WallTone>>): string {
  return JSON.stringify({ ...chosen, glass: chosen.glass === null ? null : GLASS[chosen.glass], wallTones })
}

export function checkThemes(given: unknown): null {
  const asked = objectOf(given, 'backend.setThemes takes an object')
  for (const key of ['icons', 'cursors', 'sounds']) {
    if (!Object.hasOwn(asked, key) || asked[key] === null) continue
    const name = asked[key]
    const usable = typeof name === 'string' && name.length > 0 && utf8Bytes(name) <= NAME_MAX && !name.startsWith('.') &&
      !name.includes('/') && !/\p{Cc}/u.test(name)
    if (!usable) throw badRequest(`backend.setThemes: ${key} is a theme's folder name (no slashes, at most ${NAME_MAX} bytes) or null`)
  }
  const size = asked['cursorSize']
  if (size !== undefined && size !== null && !(Number.isInteger(size) && (size as number) >= CURSOR_SIZES[0] && (size as number) <= CURSOR_SIZES[1])) {
    throw badRequest(`backend.setThemes: cursorSize is ${CURSOR_SIZES[0]} to ${CURSOR_SIZES[1]} or null`)
  }
  return null
}

export function checkLockLook(given: unknown): null {
  const asked = objectOf(given, 'backend.setLockLook takes {wallpaper?, accent?, pending?}')
  const wallpaper = asked['wallpaper']
  if (wallpaper !== undefined && wallpaper !== null && !(typeof wallpaper === 'string' && isAbsolute(wallpaper) && stat(wallpaper)?.isFile === true)) {
    throw badRequest('backend.setLockLook: wallpaper is the absolute path of an image file')
  }
  const color = asked['accent']
  if (color !== undefined && color !== null && !(typeof color === 'string' && ACCENT.test(color))) {
    throw badRequest('backend.setLockLook: accent is a colour like #FF6F59')
  }
  const pending = asked['pending']
  if (pending !== undefined && pending !== null && !(Number.isInteger(pending) && (pending as number) >= 0 && (pending as number) <= 0xffff_ffff)) {
    throw badRequest('backend.setLockLook: pending is a count')
  }
  return null
}

export class SessionAppearance {
  #chosen: Chosen
  #tones: Readonly<Record<string, WallTone>>
  #system: System = {}
  #opened: Promise<Opened | null> | null = null
  readonly #watchers = new Map<number, Watcher>()

  constructor(
    readonly store: AppearanceStore | null,
    readonly native: AppearancePortal | undefined,
    readonly log: (line: string) => void,
    readonly primary: () => string | null = () => null,
  ) {
    const saved = savedOf(store?.read() ?? null)
    this.#chosen = saved.chosen
    this.#tones = saved.tones
  }

  get chosen(): Chosen {
    return this.#chosen
  }

  set(given: unknown): null {
    const next = mergedAppearance(this.#chosen, given)
    if (JSON.stringify(next) === JSON.stringify(this.#chosen)) return null
    const before = this.#effective()
    this.#chosen = next
    this.#keep()
    this.#tell(before, {})
    return null
  }

  wallTone(output: string, tone: WallTone): void {
    if (Object.hasOwn(this.#tones, output) && this.#tones[output] === tone) return
    this.#tones = { ...this.#tones, [output]: tone }
    this.#keep()
    this.#tell(this.#effective(), { wallTones: this.#walls().wallTones })
  }

  #keep(): void {
    try {
      this.store?.write(jsonOf(this.#chosen, this.#tones))
    } catch (error) {
      this.log(`appearance: could not keep it: ${(error as Error).message}`)
    }
  }

  #walls(): { wallTones: Record<string, WallTone>; primaryOutput: string | null } {
    return { wallTones: { ...(this.#system.wallTones ?? {}), ...this.#tones }, primaryOutput: this.primary() ?? this.#system.primaryOutput ?? null }
  }

  portalFor(owner: number): AppearancePortal {
    return {
      open: async () => {
        await this.#native()
        return {
          dark: async () => this.#effective().dark,
          accent: async () => this.#effective().accent,
          walls: async () => this.#walls(),
          glass: async () => {
            const { glass, reducedTransparency, reducedMotion } = this.#effective()
            return { glass, reducedTransparency, reducedMotion }
          },
          watch: (callback: Watcher) => void this.#watchers.set(owner, callback),
        }
      },
    }
  }

  forget(owner: number): void {
    this.#watchers.delete(owner)
  }

  #native(): Promise<Opened | null> {
    this.#opened ??= this.#openNative()
    return this.#opened
  }

  async #openNative(): Promise<Opened | null> {
    if (!this.native) return null
    try {
      const opened = await this.native.open()
      const [dark, accentNow, walls, glassNow] = await Promise.all([
        opened.dark().catch(() => undefined),
        opened.accent().catch(() => undefined),
        opened.walls().catch(() => undefined),
        opened.glass().catch(() => undefined),
      ])
      this.#system = { ...(dark !== undefined && { dark }), ...(accentNow !== undefined && { accent: accentNow }), ...walls, ...glassNow }
      opened.watch((change) => this.#systemChanged(change))
      return opened
    } catch {
      return null
    }
  }

  #systemChanged(change: AppearanceChange): void {
    const before = this.#effective()
    const defined = Object.fromEntries(Object.entries(change).filter(([, value]) => value !== undefined)) as System
    this.#system = { ...this.#system, ...defined }
    const walls: AppearanceChange = {
      ...(change.wallTones !== undefined && { wallTones: this.#walls().wallTones }),
      ...(change.primaryOutput !== undefined && { primaryOutput: this.#walls().primaryOutput }),
    }
    this.#tell(before, walls)
  }

  #effective(): Effective {
    const chosen = this.#chosen
    const system = this.#system
    return {
      dark: chosen.scheme !== null ? chosen.scheme === 'dark' : (system.dark ?? false),
      accent: chosen.accent ?? system.accent ?? null,
      glass: chosen.glass ?? system.glass ?? 0,
      reducedTransparency: chosen.reducedTransparency ?? system.reducedTransparency ?? false,
      reducedMotion: chosen.reducedMotion ?? system.reducedMotion ?? false,
    }
  }

  #tell(before: Effective, extra: AppearanceChange): void {
    const after = this.#effective()
    const change: Record<string, unknown> = { ...extra }
    for (const key of Object.keys(after) as (keyof Effective)[]) if (after[key] !== before[key]) change[key] = after[key]
    if (!Object.keys(change).length) return
    for (const watcher of [...this.#watchers.values()]) watcher(change as AppearanceChange)
  }
}
