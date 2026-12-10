import { EventTarget } from '../../core/event'
import { DOMException } from '../../core/exception'
import { getters, tag } from '../../core/host'
import { loadResource } from '../../core/resources'
import { resolveUrl } from '../env'
import { dom } from '../realm'

const FROM_CSS = Symbol('css')
const FACE_BYTES = Symbol('bytes')
const FACE_KEY = Symbol('key')
const ON_LOADED = Symbol('onLoaded')
const FACE_KEYS = ['style', 'weight', 'stretch', 'unicodeRange', 'display'] as const

function sourceUrls(source: string): string[] {
  return [...source.matchAll(/url\(\s*(?:"([^"]*)"|'([^']*)'|([^)\s]*))\s*\)/g)].map((m) => resolveUrl(m[1] ?? m[2] ?? m[3] ?? ''))
}

function faceWeight(text: string): number {
  const first = text.trim().toLowerCase().split(/\s+/)[0] ?? ''
  if (first === 'bold' || first === 'bolder') return 700
  if (first === 'normal' || first === 'lighter') return first === 'normal' ? 400 : 100
  const n = Number(first)
  return Number.isFinite(n) && n >= 1 && n <= 1000 ? n : 0
}

function faceStyle(text: string): number {
  const first = text.trim().toLowerCase().split(/\s+/)[0]
  return first === 'italic' ? 1 : first === 'oblique' ? 2 : first === 'normal' ? 3 : 0
}

const STRETCH: Record<string, number> = {
  'ultra-condensed': 50, 'extra-condensed': 62.5, condensed: 75, 'semi-condensed': 87.5, normal: 100,
  'semi-expanded': 112.5, expanded: 125, 'extra-expanded': 150, 'ultra-expanded': 200,
}

function faceStretch(text: string): number {
  const first = text.trim().toLowerCase().split(/\s+/)[0] ?? ''
  if (first in STRETCH) return STRETCH[first]!
  const percent = /^(\d+(?:\.\d+)?)%$/.exec(first)
  return percent ? Number(percent[1]) : 0
}

let faceKeys = 0

export class FontFace {
  readonly family: string
  style = 'normal'
  weight = 'normal'
  stretch = 'normal'
  unicodeRange = 'U+0-10FFFF'
  display = 'auto'
  readonly loaded: Promise<FontFace>
  readonly [FACE_KEY] = ++faceKeys
  #status: 'unloaded' | 'loading' | 'loaded' | 'error' = 'unloaded'
  #urls: string[] = []
  #bytes: Uint8Array | null = null
  #settle!: (ok: boolean, error?: DOMException) => void
  #onLoaded: (() => void)[] = []

  constructor(family: string, source: unknown, descriptors?: Record<string, string>) {
    this.family = String(family)
    for (const key of FACE_KEYS) if (descriptors?.[key] !== undefined) this[key] = String(descriptors[key])
    this.loaded = new Promise<FontFace>((resolve, reject) => {
      this.#settle = (ok, error) => {
        this.#status = ok ? 'loaded' : 'error'
        if (ok) {
          resolve(this)
          for (const callback of this.#onLoaded.splice(0)) callback()
        } else reject(error ?? new DOMException('A network error occurred.', 'NetworkError'))
      }
    })
    this.loaded.catch(() => {})
    if (source === FROM_CSS) this.#settle(true)
    else if (source instanceof ArrayBuffer || ArrayBuffer.isView(source)) {
      const view = source instanceof ArrayBuffer ? new Uint8Array(source) : new Uint8Array(source.buffer, source.byteOffset, source.byteLength)
      this.#status = 'loading'
      this.#accept(view.slice(), () => this.#settle(false, new DOMException('The font data is not a font.', 'SyntaxError')))
    } else this.#urls = sourceUrls(String(source))
  }

  #accept(bytes: Uint8Array, refuse: () => void): void {
    if (!dom.fontFaceValid(bytes)) {
      refuse()
      return
    }
    this.#bytes = bytes
    this.#settle(true)
  }

  get status(): string {
    return this.#status
  }

  get [FACE_BYTES](): Uint8Array | null {
    return this.#bytes
  }

  [ON_LOADED](callback: () => void): void {
    if (this.#status === 'loaded') callback()
    else this.#onLoaded.push(callback)
  }

  load(): Promise<FontFace> {
    if (this.#status !== 'unloaded') return this.loaded
    this.#status = 'loading'
    const next = (urls: string[]): void => {
      if (!urls.length) {
        this.#settle(false)
        return
      }
      loadResource(urls[0]!, 'font', '', (bytes) => (bytes ? this.#accept(bytes, () => next(urls.slice(1))) : next(urls.slice(1))))
    }
    next(this.#urls)
    return this.loaded
  }
}
tag(FontFace)

const FACE_DESCRIPTORS = ['style', 'weight', 'stretch', 'unicode-range', 'display'] as const

function faceOfRule(text: string): FontFace | null {
  const body = text.slice(text.indexOf('{') + 1, text.lastIndexOf('}'))
  const value = (name: string) => new RegExp(`(?:^|;)\\s*${name}\\s*:\\s*([^;]+)`, 'i').exec(body)?.[1]?.trim() ?? null
  const family = value('font-family')?.replace(/^(['"])(.*)\1$/, '$2')
  if (!family) return null
  const descriptors: Record<string, string> = {}
  for (const name of FACE_DESCRIPTORS) {
    const found = value(`font-${name}`) ?? (name === 'unicode-range' || name === 'display' ? value(name === 'display' ? 'font-display' : name) : null)
    if (found) descriptors[name === 'unicode-range' ? 'unicodeRange' : name] = found
  }
  return new FontFace(family, FROM_CSS, descriptors)
}

function unquoted(name: string): string {
  return name.trim().replace(/^(['"])(.*)\1$/, '$2')
}

function fontFamilies(font: string): string[] | null {
  const block = dom.styleSet('', 'font', font, 0)
  const list = block === null ? '' : dom.styleGet(block, 'font-family')
  if (!list) return null
  const names: string[] = []
  let current = ''
  let quote = ''
  for (const c of list) {
    if (quote) {
      if (c === quote) quote = ''
      else current += c
    } else if (c === '"' || c === "'") quote = c
    else if (c === ',') {
      names.push(current)
      current = ''
    } else current += c
  }
  names.push(current)
  return names.map((name) => name.trim().replace(/\s+/g, ' ').toLowerCase()).filter(Boolean)
}

function covers(range: string, points: number[]): boolean {
  const spans = range.split(',').map((part) => {
    const m = /^\s*u\+([0-9a-f?]{1,6})(?:-([0-9a-f]{1,6}))?\s*$/i.exec(part)
    if (!m) return null
    const low = parseInt(m[1]!.replace(/\?/g, '0'), 16)
    const high = m[2] ? parseInt(m[2], 16) : parseInt(m[1]!.replace(/\?/g, 'f'), 16)
    return [low, high] as const
  }).filter((span): span is readonly [number, number] => span !== null)
  return spans.length === 0 || points.some((p) => spans.some(([low, high]) => p >= low && p <= high))
}

export class FontFaceSet extends EventTarget {
  readonly #faces = new Set<FontFace>()
  readonly #fromCss = new Map<string, FontFace>()
  readonly ready: Promise<FontFaceSet>
  rules: (() => readonly string[]) | null = null

  constructor() {
    super()
    this.ready = Promise.resolve(this)
  }

  #all(): FontFace[] {
    const css: FontFace[] = []
    const seen = new Set<string>()
    for (const text of this.rules?.() ?? []) {
      if (seen.has(text)) continue
      seen.add(text)
      const face = this.#fromCss.get(text) ?? faceOfRule(text)
      if (!face) continue
      this.#fromCss.set(text, face)
      css.push(face)
    }
    for (const text of [...this.#fromCss.keys()]) if (!seen.has(text)) this.#fromCss.delete(text)
    return [...css, ...this.#faces]
  }

  get size(): number {
    return this.#all().length
  }
  add(face: FontFace): this {
    if (this.#faces.has(face)) return this
    this.#faces.add(face)
    face[ON_LOADED](() => {
      const bytes = face[FACE_BYTES]
      if (bytes && this.#faces.has(face)) {
        dom.fontFaceAdd(face[FACE_KEY], bytes, face.family, faceWeight(face.weight), faceStyle(face.style), faceStretch(face.stretch))
      }
    })
    return this
  }
  delete(face: FontFace): boolean {
    if (!this.#faces.delete(face)) return false
    if (face[FACE_BYTES]) dom.fontFaceRemove(face[FACE_KEY])
    return true
  }
  has(face: FontFace): boolean {
    return this.#all().includes(face)
  }
  clear(): void {
    for (const face of [...this.#faces]) this.delete(face)
  }
  #matching(font: string, text: string): FontFace[] {
    const families = fontFamilies(String(font))
    if (!families) throw new DOMException(`'${font}' is not a valid font`, 'SyntaxError')
    const points = [...String(text)].map((c) => c.codePointAt(0)!)
    const faces = this.#all()
    return families.flatMap((family) => faces.filter((face) => unquoted(face.family).toLowerCase() === family && covers(face.unicodeRange, points)))
  }
  check(font: string, text = ' '): boolean {
    return this.#matching(font, text).every((face) => face.status === 'loaded')
  }
  load(font: string, text = ' '): Promise<FontFace[]> {
    try {
      return Promise.all(this.#matching(font, text).map((face) => face.load()))
    } catch (error) {
      return Promise.reject(error)
    }
  }
  forEach(callback: (face: FontFace, key: FontFace, set: FontFaceSet) => void, thisArg?: unknown): void {
    for (const face of this.#all()) callback.call(thisArg, face, face, this)
  }
  values(): IterableIterator<FontFace> {
    return this.#all().values()
  }
  keys(): IterableIterator<FontFace> {
    return this.#all().values()
  }
  entries(): IterableIterator<[FontFace, FontFace]> {
    return this.#all().map((face): [FontFace, FontFace] => [face, face]).values()
  }
  [Symbol.iterator](): IterableIterator<FontFace> {
    return this.#all().values()
  }
}
getters(FontFaceSet.prototype, { status: 'loaded' })
tag(FontFaceSet)

export const fontFaces = new FontFaceSet()
