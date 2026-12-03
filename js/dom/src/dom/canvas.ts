import { DOMException } from '../core/exception'
import { tag } from '../core/host'
import { ImageData } from '../core/imagedata'
import { parseColor, type Rgba } from './canvas/color'
import { parseFilter } from './canvas/filter'
import { origins } from './canvas/origin'
import { COMMANDS, Path2D } from './canvas/path'
import { CommandWriter } from './canvas/writer'
import { DOMMatrix } from './geometry'
import { canvasRealm, canvasSources, canvasVersions, drawable, SURFACE, type CanvasElement, type Drawable } from './canvas/surface'

export { Path2D }

const finite = Number.isFinite

export { canvasSources, canvasVersions, SURFACE, type CanvasElement, type CanvasNative, type Surface } from './canvas/surface'

export class TextMetrics {
  readonly width: number
  readonly actualBoundingBoxLeft: number
  readonly actualBoundingBoxRight: number
  readonly actualBoundingBoxAscent: number
  readonly actualBoundingBoxDescent: number
  readonly fontBoundingBoxAscent: number
  readonly fontBoundingBoxDescent: number
  readonly emHeightAscent: number
  readonly emHeightDescent: number
  readonly hangingBaseline = 0
  readonly alphabeticBaseline = 0
  readonly ideographicBaseline = 0

  constructor(m: ArrayLike<number>) {
    this.width = m[0] ?? 0
    this.actualBoundingBoxLeft = m[1] ?? 0
    this.actualBoundingBoxRight = m[2] ?? 0
    this.actualBoundingBoxAscent = m[3] ?? 0
    this.actualBoundingBoxDescent = m[4] ?? 0
    this.fontBoundingBoxAscent = m[5] ?? 0
    this.fontBoundingBoxDescent = m[6] ?? 0
    this.emHeightAscent = this.fontBoundingBoxAscent
    this.emHeightDescent = this.fontBoundingBoxDescent
  }
}
tag(TextMetrics)

function aligned(m: ArrayLike<number> | undefined, s: { align: string, baseline: string, direction: string }): number[] {
  const [w = 0, l = 0, r = 0, a = 0, d = 0, fa = 0, fd = 0] = Array.from(m ?? [])
  const rtl = s.direction === 'rtl'
  const dx = s.align === 'center' ? -w / 2 : s.align === 'left' || (s.align === 'start' && !rtl) || (s.align === 'end' && rtl) ? 0 : -w
  const dy = { top: fa, hanging: fa * 0.8, middle: (fa - fd) / 2, ideographic: -fd, bottom: -fd }[s.baseline] ?? 0
  return [w, l - dx, r + dx, a - dy, d + dy, fa - dy, fd + dy]
}

const PAINT = Symbol('paint')
const RESIZED = Symbol('resized')

interface GradientPaint {
  version: number
  readonly kind: 1 | 2
  readonly coords: readonly number[]
  readonly stops: [number, Rgba][]
}

export class CanvasGradient {
  readonly [PAINT]: GradientPaint

  constructor(kind: 1 | 2, coords: readonly number[]) {
    this[PAINT] = { version: 0, kind, coords, stops: [] }
  }

  addColorStop(offset: number, color: string): void {
    const rgba = parseColor(String(color))
    if (!rgba || !(offset >= 0 && offset <= 1)) throw new DOMException(`addColorStop(${offset}, ${color})`, 'SyntaxError')
    const paint = this[PAINT]
    paint.stops.push([offset, rgba])
    paint.stops.sort((a, b) => a[0] - b[0])
    paint.version++
  }
}

type Matrix = [number, number, number, number, number, number]

const REPEATS = ['repeat', 'repeat-x', 'repeat-y', 'no-repeat']

interface PatternPaint {
  version: number
  readonly source: Drawable
  readonly repetition: number
  m: Matrix
  readonly held: unknown
}

export class CanvasPattern {
  readonly [PAINT]: PatternPaint

  constructor(source: Drawable, repetition: number, held: unknown = null) {
    this[PAINT] = { version: 0, source, repetition, m: [1, 0, 0, 1, 0, 0], held }
  }

  setTransform(t: { a?: number; b?: number; c?: number; d?: number; e?: number; f?: number } = {}): void {
    const paint = this[PAINT]
    paint.m = [t.a ?? 1, t.b ?? 0, t.c ?? 0, t.d ?? 1, t.e ?? 0, t.f ?? 0]
    paint.version++
  }
}

type Style = string | CanvasGradient | CanvasPattern | object

interface Spacing {
  letter: number
  word: number
  units: number
}

const LENGTH = /^([+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:e[+-]?\d+)?)(px|em|rem|pt|pc|in|cm|mm|q)?$/i
const PX: Record<string, number> = { px: 1, rem: 16, pt: 4 / 3, pc: 16, in: 96, cm: 96 / 2.54, mm: 96 / 25.4, q: 96 / 101.6 }

function parseLength(v: unknown): { text: string; value: number; em: boolean } | null {
  const m = LENGTH.exec(String(v).trim())
  if (!m) return null
  const n = Number(m[1])
  const unit = (m[2] ?? '').toLowerCase()
  if (!Number.isFinite(n) || (!unit && n !== 0)) return null
  const u = unit || 'px'
  return { text: `${n}${u}`, value: u === 'em' ? n : n * PX[u]!, em: u === 'em' }
}

interface State {
  m: Matrix
  fill: Style
  stroke: Style
  lineWidth: number
  cap: string
  join: string
  miter: number
  dash: number[]
  dashOffset: number
  alpha: number
  gco: string
  font: string
  letterSpacing: string
  wordSpacing: string
  spacing: Spacing
  align: string
  baseline: string
  direction: string
  shadow: { color: string; rgba: Rgba; blur: number; x: number; y: number }
  filter: string
  filters: number[][]
  smoothing: boolean
  smoothingQuality: string
}

const M = 1, FILL = 2, STROKE = 4, LINE_WIDTH = 8, LINE = 16, DASH = 32, ALPHA = 64, GCO = 128, FONT = 256, TEXT = 512, SHADOW = 1024, FILTER = 2048
const SMOOTHING = 4096
const ALL = 8191
const LINES = LINE_WIDTH | LINE | DASH
const NEEDS_FILL = M | FILL | ALPHA | GCO | SHADOW | FILTER | SMOOTHING
const NEEDS_STROKE = M | STROKE | LINES | ALPHA | GCO | SHADOW | FILTER | SMOOTHING
const NEEDS_IMAGE = M | ALPHA | GCO | SHADOW | FILTER | SMOOTHING

interface Sent {
  dirty: number
  fill: number
  stroke: number
}

function styleVersion(style: Style): number {
  return style instanceof CanvasGradient || style instanceof CanvasPattern ? style[PAINT].version : -1
}

const Sub = {
  Save: 1, Restore: 2, SetTransform: 3, FillStyle: 4, StrokeStyle: 5, LineWidth: 6, Line: 7, Dash: 8, Alpha: 9, Composite: 10, Font: 11, Text: 12, Shadow: 13, Filter: 14, Spacing: 15,
  Smoothing: 16,
  BeginPath: 20, MoveTo: 21, LineTo: 22, Quadratic: 23, Bezier: 24, Arc: 25, ArcTo: 26, Ellipse: 27, Rect: 28, RoundRect: 29, ClosePath: 30, SvgPath: 31,
  Fill: 40, Stroke: 41, Clip: 42, Rects: 43, DrawText: 44, DrawImage: 45, PutImageData: 46, Wipe: 47, PutImageDataAttached: 48,
} as const

const ATTACHED_PUT_BYTES = 4096

const CAPS = ['butt', 'round', 'square'], JOINS = ['miter', 'round', 'bevel']
const ALIGNS = ['start', 'end', 'left', 'right', 'center'], BASELINES = ['alphabetic', 'top', 'hanging', 'middle', 'ideographic', 'bottom']
const DIRECTIONS = ['inherit', 'ltr', 'rtl']
const SMOOTHING_QUALITIES = ['low', 'medium', 'high']
const COMPOSITES = ['source-over', 'source-in', 'source-out', 'source-atop', 'destination-over', 'destination-in', 'destination-out', 'destination-atop',
  'lighter', 'copy', 'xor', 'multiply', 'screen', 'overlay', 'darken', 'lighten', 'color-dodge', 'color-burn', 'hard-light', 'soft-light',
  'difference', 'exclusion', 'hue', 'saturation', 'color', 'luminosity']

let takeCommands: (context: Context2d) => Uint8Array
let hasCommands: (context: Context2d) => boolean
let wipeCommand: (context: Context2d) => void

class Context2d {
  #state: State = Context2d.#initial()
  #stack: State[] = []
  #sent: Sent = { dirty: ALL, fill: -1, stroke: -1 }
  #sentStack: Sent[] = []
  readonly #out = new CommandWriter()
  #size: [number, number]

  constructor(readonly canvas: CanvasElement) {
    this.#size = [canvas.width, canvas.height]
  }

  static {
    takeCommands = (context) => context.#out.take()
    hasCommands = (context) => context.#out.len > 0
    wipeCommand = (context) => void context.#cmd().u8(Sub.Wipe)
  }

  static #initial(): State {
    return {
      m: [1, 0, 0, 1, 0, 0], fill: '#000000', stroke: '#000000', lineWidth: 1, cap: 'butt', join: 'miter', miter: 10, dash: [], dashOffset: 0, alpha: 1,
      gco: 'source-over', font: '10px sans-serif', letterSpacing: '0px', wordSpacing: '0px', spacing: { letter: 0, word: 0, units: 0 }, align: 'start',
      baseline: 'alphabetic', direction: 'inherit', shadow: { color: 'rgba(0, 0, 0, 0)', rgba: [0, 0, 0, 0], blur: 0, x: 0, y: 0 }, filter: 'none', filters: [],
      smoothing: true, smoothingQuality: 'low',
    }
  }

  #changed(bits: number): void {
    this.#sent.dirty |= bits
  }
  #shadow(key: 'blur' | 'x' | 'y', v: number): void {
    if (Number.isFinite(v) && (key !== 'blur' || v >= 0) && v !== this.#state.shadow[key]) {
      this.#state.shadow = { ...this.#state.shadow, [key]: v }
      this.#changed(SHADOW)
    }
  }
  #pattern(v: unknown): void {
    if (v instanceof CanvasPattern && !v[PAINT].source.clean) origins.taint(this.canvas)
  }

  #set<K extends keyof State>(key: K, v: State[K], bits: number, valid: () => unknown): void {
    if (v !== this.#state[key] && valid()) {
      this.#state[key] = v
      this.#changed(bits)
    }
  }

  get filter(): string {
    return this.#state.filter
  }
  set filter(v: string) {
    const text = String(v)
    const filters = parseFilter(text)
    if (!filters || text === this.#state.filter) return
    this.#state.filter = text
    this.#state.filters = filters
    this.#changed(FILTER)
  }

  get shadowColor(): string {
    return this.#state.shadow.color
  }
  set shadowColor(v: string) {
    const rgba = parseColor(String(v))
    if (rgba) {
      this.#state.shadow = { ...this.#state.shadow, color: String(v), rgba }
      this.#changed(SHADOW)
    }
  }
  get shadowBlur(): number {
    return this.#state.shadow.blur
  }
  set shadowBlur(v: number) {
    this.#shadow('blur', v)
  }
  get shadowOffsetX(): number {
    return this.#state.shadow.x
  }
  set shadowOffsetX(v: number) {
    this.#shadow('x', v)
  }
  get shadowOffsetY(): number {
    return this.#state.shadow.y
  }
  set shadowOffsetY(v: number) {
    this.#shadow('y', v)
  }

  get fillStyle(): Style {
    return this.#state.fill
  }
  set fillStyle(v: Style) {
    this.#pattern(v)
    this.#set('fill', v, FILL, () => (typeof v === 'string' ? parseColor(v) : v instanceof CanvasGradient || v instanceof CanvasPattern))
  }
  get strokeStyle(): Style {
    return this.#state.stroke
  }
  set strokeStyle(v: Style) {
    this.#pattern(v)
    this.#set('stroke', v, STROKE, () => (typeof v === 'string' ? parseColor(v) : v instanceof CanvasGradient || v instanceof CanvasPattern))
  }
  get lineWidth(): number {
    return this.#state.lineWidth
  }
  set lineWidth(v: number) {
    this.#set('lineWidth', v, LINE_WIDTH, () => v > 0 && Number.isFinite(v))
  }
  get lineCap(): string {
    return this.#state.cap
  }
  set lineCap(v: string) {
    this.#set('cap', v, LINE, () => CAPS.includes(v))
  }
  get lineJoin(): string {
    return this.#state.join
  }
  set lineJoin(v: string) {
    this.#set('join', v, LINE, () => JOINS.includes(v))
  }
  get miterLimit(): number {
    return this.#state.miter
  }
  set miterLimit(v: number) {
    this.#set('miter', v, LINE, () => v > 0 && Number.isFinite(v))
  }
  get lineDashOffset(): number {
    return this.#state.dashOffset
  }
  set lineDashOffset(v: number) {
    this.#set('dashOffset', v, DASH, () => Number.isFinite(v))
  }
  setLineDash(segments: number[]): void {
    if (segments.some((s) => !(s >= 0) || !Number.isFinite(s))) return
    this.#state.dash = segments.length % 2 ? [...segments, ...segments] : [...segments]
    this.#changed(DASH)
  }
  getLineDash(): number[] {
    return [...this.#state.dash]
  }
  get imageSmoothingEnabled(): boolean {
    return this.#state.smoothing
  }
  set imageSmoothingEnabled(v: boolean) {
    this.#set('smoothing', !!v, SMOOTHING, () => true)
  }
  get imageSmoothingQuality(): string {
    return this.#state.smoothingQuality
  }
  set imageSmoothingQuality(v: string) {
    this.#set('smoothingQuality', v, SMOOTHING, () => SMOOTHING_QUALITIES.includes(v))
  }
  get globalAlpha(): number {
    return this.#state.alpha
  }
  set globalAlpha(v: number) {
    this.#set('alpha', v, ALPHA, () => v >= 0 && v <= 1)
  }
  get globalCompositeOperation(): string {
    return this.#state.gco
  }
  set globalCompositeOperation(v: string) {
    this.#set('gco', v, GCO, () => COMPOSITES.includes(v))
  }
  get font(): string {
    return this.#state.font
  }
  set font(v: string) {
    this.#set('font', v, FONT, () => typeof v === 'string' && v.trim())
  }
  get letterSpacing(): string {
    return this.#state.letterSpacing
  }
  set letterSpacing(v: string) {
    this.#spacing('letter', v)
  }
  get wordSpacing(): string {
    return this.#state.wordSpacing
  }
  set wordSpacing(v: string) {
    this.#spacing('word', v)
  }
  #spacing(which: 'letter' | 'word', v: unknown): void {
    const length = parseLength(v)
    const key = which === 'letter' ? 'letterSpacing' : 'wordSpacing'
    if (!length || length.text === this.#state[key]) return
    const bit = which === 'letter' ? 1 : 2
    const old = this.#state.spacing
    this.#state[key] = length.text
    this.#state.spacing = { ...old, [which]: length.value, units: length.em ? old.units | bit : old.units & ~bit }
    this.#changed(FONT)
  }
  get textAlign(): string {
    return this.#state.align
  }
  set textAlign(v: string) {
    this.#set('align', v, TEXT, () => ALIGNS.includes(v))
  }
  get textBaseline(): string {
    return this.#state.baseline
  }
  set textBaseline(v: string) {
    this.#set('baseline', v, TEXT, () => BASELINES.includes(v))
  }
  get direction(): string {
    return this.#state.direction
  }
  set direction(v: string) {
    this.#set('direction', v, TEXT, () => DIRECTIONS.includes(v))
  }

  save(): void {
    this.#check()
    this.#stack.push({ ...this.#state, m: [...this.#state.m] as Matrix, dash: [...this.#state.dash] })
    this.#sentStack.push({ ...this.#sent })
    this.#cmd().u8(Sub.Save)
  }
  restore(): void {
    this.#check()
    const state = this.#stack.pop()
    if (!state) return
    this.#state = state
    this.#sent = this.#sentStack.pop() ?? { dirty: ALL, fill: -1, stroke: -1 }
    this.#cmd().u8(Sub.Restore)
  }
  reset(): void {
    this.#check()
    while (this.#stack.length) this.restore()
    this.#state = Context2d.#initial()
    this.#changed(ALL)
    this.#sync(M)
    this.#cmd().u8(Sub.Rects).u8(2).f32(0, 0, this.canvas.width, this.canvas.height)
  }

  setTransform(a: number | { a?: number; b?: number; c?: number; d?: number; e?: number; f?: number } = {}, b?: number, c?: number, d?: number, e?: number, f?: number): void {
    const m = typeof a === 'object' ? [a.a ?? 1, a.b ?? 0, a.c ?? 0, a.d ?? 1, a.e ?? 0, a.f ?? 0] : [a, b!, c!, d!, e!, f!]
    if (m.every(Number.isFinite)) {
      this.#state.m = m as Matrix
      this.#changed(M)
    }
  }
  resetTransform(): void {
    this.#state.m = [1, 0, 0, 1, 0, 0]
    this.#changed(M)
  }
  transform(a: number, b: number, c: number, d: number, e: number, f: number): void {
    if (![a, b, c, d, e, f].every(Number.isFinite)) return
    const [A, B, C, D, E, F] = this.#state.m
    this.#state.m = [A * a + C * b, B * a + D * b, A * c + C * d, B * c + D * d, A * e + C * f + E, B * e + D * f + F]
    this.#changed(M)
  }
  translate(x: number, y: number): void {
    this.transform(1, 0, 0, 1, x, y)
  }
  scale(x: number, y: number): void {
    this.transform(x, 0, 0, y, 0, 0)
  }
  rotate(angle: number): void {
    const cos = Math.cos(angle), sin = Math.sin(angle)
    this.transform(cos, sin, -sin, cos, 0, 0)
  }
  getTransform(): DOMMatrix {
    return new DOMMatrix(this.#state.m)
  }

  beginPath(): void {
    this.#check()
    this.#cmd().u8(Sub.BeginPath)
  }
  closePath(): void {
    this.#check()
    this.#cmd().u8(Sub.ClosePath)
  }
  moveTo(x: number, y: number): void {
    this.#path(Sub.MoveTo, finite(x) && finite(y))?.f(x).f(y)
  }
  lineTo(x: number, y: number): void {
    this.#path(Sub.LineTo, finite(x) && finite(y))?.f(x).f(y)
  }
  quadraticCurveTo(cx: number, cy: number, x: number, y: number): void {
    this.#path(Sub.Quadratic, finite(cx) && finite(cy) && finite(x) && finite(y))?.f(cx).f(cy).f(x).f(y)
  }
  bezierCurveTo(c1x: number, c1y: number, c2x: number, c2y: number, x: number, y: number): void {
    this.#path(Sub.Bezier, finite(c1x) && finite(c1y) && finite(c2x) && finite(c2y) && finite(x) && finite(y))?.f(c1x).f(c1y).f(c2x).f(c2y).f(x).f(y)
  }
  arc(x: number, y: number, r: number, a0: number, a1: number, ccw = false): void {
    if (r < 0) throw new DOMException(`arc radius ${r}`, 'IndexSizeError')
    this.#path(Sub.Arc, finite(x) && finite(y) && finite(r) && finite(a0) && finite(a1))?.f(x).f(y).f(r).f(a0).f(a1).u8(ccw ? 1 : 0)
  }
  arcTo(x1: number, y1: number, x2: number, y2: number, r: number): void {
    if (r < 0) throw new DOMException(`arcTo radius ${r}`, 'IndexSizeError')
    this.#path(Sub.ArcTo, finite(x1) && finite(y1) && finite(x2) && finite(y2) && finite(r))?.f(x1).f(y1).f(x2).f(y2).f(r)
  }
  ellipse(x: number, y: number, rx: number, ry: number, rotation: number, a0: number, a1: number, ccw = false): void {
    if (rx < 0 || ry < 0) throw new DOMException(`ellipse radii ${rx} ${ry}`, 'IndexSizeError')
    this.#path(Sub.Ellipse, finite(x) && finite(y) && finite(rx) && finite(ry) && finite(rotation) && finite(a0) && finite(a1))?.f(x).f(y).f(rx).f(ry).f(rotation).f(a0).f(a1).u8(ccw ? 1 : 0)
  }
  rect(x: number, y: number, w: number, h: number): void {
    this.#path(Sub.Rect, finite(x) && finite(y) && finite(w) && finite(h))?.f(x).f(y).f(w).f(h)
  }
  roundRect(x: number, y: number, w: number, h: number, radii: number | { x?: number } | (number | { x?: number })[] = 0): void {
    const list = (Array.isArray(radii) ? radii : [radii]).map((r) => (typeof r === 'number' ? r : (r?.x ?? 0)))
    const [tl, tr = tl, br = tl, bl = tr] = list.length === 3 ? [list[0]!, list[1]!, list[2]!, list[1]!] : (list as [number, number?, number?, number?])
    this.#path(Sub.RoundRect, finite(x) && finite(y) && finite(w) && finite(h) && finite(tl) && finite(tr) && finite(br) && finite(bl))?.f(x).f(y).f(w).f(h).f(tl!).f(tr!).f(br!).f(bl!)
  }

  fill(rule?: unknown, rule2?: string): void {
    this.#area(Sub.Fill, NEEDS_FILL, rule, rule2)
  }
  stroke(path?: unknown): void {
    if (path instanceof Path2D) {
      this.#replay(path)
      return this.stroke()
    }
    if (path !== undefined) return
    this.#check()
    this.#sync(NEEDS_STROKE)
    this.#cmd().u8(Sub.Stroke)
  }
  clip(rule?: unknown, rule2?: string): void {
    this.#area(Sub.Clip, M, rule, rule2)
  }
  #area(sub: number, needs: number, rule: unknown = 'nonzero', rule2?: string): void {
    if (rule instanceof Path2D) {
      this.#replay(rule)
      rule = rule2 ?? 'nonzero'
    }
    if (typeof rule !== 'string') return
    this.#check()
    this.#sync(needs)
    this.#cmd().u8(sub).u8(rule === 'evenodd' ? 1 : 0)
  }
  fillRect(x: number, y: number, w: number, h: number): void {
    this.#rects(0, x, y, w, h)
  }
  strokeRect(x: number, y: number, w: number, h: number): void {
    this.#rects(1, x, y, w, h)
  }
  clearRect(x: number, y: number, w: number, h: number): void {
    this.#rects(2, x, y, w, h)
  }
  fillText(text: string, x: number, y: number, maxWidth?: number): void {
    this.#text(0, text, x, y, maxWidth)
  }
  strokeText(text: string, x: number, y: number, maxWidth?: number): void {
    this.#text(1, text, x, y, maxWidth)
  }
  measureText(text: string): TextMetrics {
    const sp = this.#state.spacing
    const { id, native } = this.canvas[SURFACE]
    return new TextMetrics(aligned(native.measureText(id, this.#state.font, String(text), sp.letter, sp.word, sp.units), this.#state))
  }
  drawImage(source: unknown, ...a: number[]): void {
    this.#check()
    const image = drawable(source)
    if (!image || image.usable === 'pending') return
    if (image.usable === 'broken') throw new DOMException("Failed to execute 'drawImage' on 'CanvasRenderingContext2D': The HTMLImageElement provided is in the 'broken' state.", 'InvalidStateError')
    const { width: iw, height: ih } = image
    const [sx, sy, sw, sh, dx, dy, dw, dh] =
      a.length >= 8 ? a : a.length >= 4 ? [0, 0, iw, ih, a[0]!, a[1]!, a[2]!, a[3]!] : [0, 0, iw, ih, a[0]!, a[1]!, iw, ih]
    if (![sx, sy, dx, dy].every(Number.isFinite)) return
    if (!image.clean) origins.taint(this.canvas)
    this.#sync(NEEDS_IMAGE)
    this.#cmd().u8(Sub.DrawImage).u8(image.kind).u32(image.id).u8(image.clean ? 1 : 0).f32(sx!, sy!, sw!, sh!, dx!, dy!, dw!, dh!)
  }

  createLinearGradient(x0: number, y0: number, x1: number, y1: number): CanvasGradient {
    return new CanvasGradient(1, [x0, y0, x1, y1])
  }
  createRadialGradient(x0: number, y0: number, r0: number, x1: number, y1: number, r1: number): CanvasGradient {
    return new CanvasGradient(2, [x0, y0, r0, x1, y1, r1])
  }
  createConicGradient(): CanvasGradient {
    return new CanvasGradient(1, [0, 0, 0, 0])
  }
  createPattern(image: unknown, repetition: string | null = 'repeat'): CanvasPattern | null {
    const source = drawable(image)
    if (!source) throw new TypeError('createPattern: an <img>, a canvas or an ImageBitmap')
    const rep = repetition === null || repetition === '' ? 0 : REPEATS.indexOf(String(repetition))
    if (rep < 0) throw new DOMException(`createPattern repetition ${repetition}`, 'SyntaxError')
    if (source.kind === 1 && (!source.width || !source.height)) throw new DOMException('createPattern of an empty canvas', 'InvalidStateError')
    if (source.usable === 'pending') return null
    if (source.usable === 'broken') throw new DOMException("Failed to execute 'createPattern' on 'CanvasRenderingContext2D': Source image is in the 'broken' state.", 'InvalidStateError')
    const kept = canvasSources.snapshot(image)
    return new CanvasPattern(kept === image ? source : (drawable(kept) ?? source), rep, kept)
  }
  getImageData(sx: number, sy: number, sw: number, sh: number): ImageData {
    if (![sx, sy, sw, sh].every(Number.isFinite)) throw new TypeError('getImageData: non-finite argument')
    if (!sw || !sh) throw new DOMException('getImageData: zero width or height', 'IndexSizeError')
    const width = Math.abs(Math.trunc(sw)), height = Math.abs(Math.trunc(sh))
    if (width * height > canvasLimits()[1]) throw new RangeError(`getImageData: ${width}x${height} is more pixels than any canvas has`)
    origins.check(this.canvas, "Failed to execute 'getImageData' on 'CanvasRenderingContext2D': The canvas has been tainted by cross-origin data.")
    const bytes = canvases.pixels(this.canvas, sx, sy, sw, sh)
    const data = bytes && bytes.length === width * height * 4 ? new Uint8ClampedArray(bytes.buffer, bytes.byteOffset, bytes.length) : new Uint8ClampedArray(width * height * 4)
    return new ImageData(data, width, height)
  }
  createImageData(w: number | { width: number; height: number }, h?: number): ImageData {
    const [width, height] = typeof w === 'number' ? [w, h ?? 0] : [w.width, w.height]
    return new ImageData(Math.abs(Math.trunc(width)), Math.abs(Math.trunc(height)))
  }
  putImageData(image: { width: number; height: number; data: ArrayLike<number> & { buffer?: ArrayBufferLike; byteOffset?: number; byteLength?: number } }, dx: number, dy: number, dirtyX = 0, dirtyY = 0, dirtyW?: number, dirtyH?: number): void {
    this.#check()
    const { width, height, data } = image
    if (![dx, dy, dirtyX, dirtyY].every(Number.isFinite) || data.length !== width * height * 4) return
    if (ArrayBuffer.isView(data) && data.byteLength >= ATTACHED_PUT_BYTES && !(typeof SharedArrayBuffer === 'function' && data.buffer instanceof SharedArrayBuffer)) {
      this.#cmd().u8(Sub.PutImageDataAttached).f32(dx, dy, dirtyX, dirtyY, dirtyW ?? width, dirtyH ?? height).u32(width).u32(height)
      canvases.send(this, data)
      return
    }
    const raw = data.buffer ? new Uint8Array(data.buffer, data.byteOffset ?? 0, data.byteLength ?? data.length) : Uint8Array.from(data)
    this.#cmd().u8(Sub.PutImageData).f32(dx, dy, dirtyX, dirtyY, dirtyW ?? width, dirtyH ?? height).u32(width).u32(height).bytes(raw)
  }
  isPointInPath(): boolean {
    return false
  }

  #replay(path: Path2D): void {
    this.beginPath()
    for (const command of path[COMMANDS]) {
      if (command[0] === 'svg') this.#svgPath(command[1] as string, command.slice(2) as number[])
      else (this as unknown as Record<string, (...a: number[]) => void>)[command[0]]!(...(command.slice(1) as number[]))
    }
  }

  #svgPath(d: string, m: number[]): void {
    this.#check()
    if (!m.every(Number.isFinite)) return
    this.#sync(M)
    this.#cmd().u8(Sub.SvgPath).str(d).f32(...m)
  }
  isPointInStroke(): boolean {
    return false
  }
  getContextAttributes(): { alpha: boolean; desynchronized: boolean } {
    return { alpha: true, desynchronized: false }
  }

  #check(): void {
    const { width, height } = this.canvas
    if (width === this.#size[0] && height === this.#size[1]) return
    this[RESIZED]()
  }

  [RESIZED](): void {
    this.#size = [this.canvas.width, this.canvas.height]
    if (!canvasFits(this.canvas)) tooLarge(this.canvas)
    this.#state = Context2d.#initial()
    this.#stack = []
    this.#sent = { dirty: ALL, fill: -1, stroke: -1 }
    this.#sentStack = []
    this.#out.take()
  }

  #cmd(): CommandWriter {
    canvases.writing(this)
    return this.#out
  }

  #path(code: number, ok: boolean): CommandWriter | null {
    this.#check()
    if (!ok) return null
    this.#sync(M)
    return this.#cmd().u8(code)
  }

  #rects(kind: 0 | 1 | 2, x: number, y: number, w: number, h: number): void {
    this.#check()
    if (!(finite(x) && finite(y) && finite(w) && finite(h))) return
    this.#sync(kind === 0 ? NEEDS_FILL : kind === 1 ? NEEDS_STROKE : M)
    this.#cmd().u8(Sub.Rects).u8(kind).f(x).f(y).f(w).f(h)
  }

  #text(kind: 0 | 1, text: string, x: number, y: number, maxWidth?: number): void {
    this.#check()
    if (!(finite(x) && finite(y))) return
    this.#sync((kind ? NEEDS_STROKE : NEEDS_FILL) | FONT | TEXT)
    this.#cmd().u8(Sub.DrawText).u8(kind).str(String(text)).f32(x, y, maxWidth === undefined || !(maxWidth >= 0) ? NaN : maxWidth)
  }

  #sync(need: number): void {
    const s = this.#state, sent = this.#sent
    let send = need & sent.dirty
    if (need & FILL && !(send & FILL) && typeof s.fill !== 'string' && styleVersion(s.fill) !== sent.fill) send |= FILL
    if (need & STROKE && !(send & STROKE) && typeof s.stroke !== 'string' && styleVersion(s.stroke) !== sent.stroke) send |= STROKE
    if (send === 0) return
    sent.dirty &= ~send
    canvases.writing(this)
    const out = this.#out
    if (send & M) out.u8(Sub.SetTransform).f32(...s.m)
    if (send & FILL) {
      this.#paint(out.u8(Sub.FillStyle), s.fill)
      sent.fill = styleVersion(s.fill)
    }
    if (send & STROKE) {
      this.#paint(out.u8(Sub.StrokeStyle), s.stroke)
      sent.stroke = styleVersion(s.stroke)
    }
    if (send & LINE_WIDTH) out.u8(Sub.LineWidth).f32(s.lineWidth)
    if (send & LINE) out.u8(Sub.Line).u8(CAPS.indexOf(s.cap)).u8(JOINS.indexOf(s.join)).f32(s.miter)
    if (send & DASH) out.u8(Sub.Dash).u32(s.dash.length).f32(...s.dash, s.dashOffset)
    if (send & ALPHA) out.u8(Sub.Alpha).f32(s.alpha)
    if (send & GCO) out.u8(Sub.Composite).u8(COMPOSITES.indexOf(s.gco))
    if (send & FONT) out.u8(Sub.Font).str(s.font).u8(Sub.Spacing).f32(s.spacing.letter, s.spacing.word).u8(s.spacing.units)
    if (send & SHADOW) {
      const sh = s.shadow
      out.u8(Sub.Shadow).f32(...sh.rgba, sh.blur, sh.x, sh.y)
    }
    if (send & FILTER) {
      out.u8(Sub.Filter).u32(s.filters.length)
      for (const [kind, ...values] of s.filters) out.u8(kind!).f32(...values)
    }
    if (send & TEXT) out.u8(Sub.Text).u8(ALIGNS.indexOf(s.align)).u8(BASELINES.indexOf(s.baseline)).u8(DIRECTIONS.indexOf(s.direction))
    if (send & SMOOTHING) out.u8(Sub.Smoothing).u8(s.smoothing ? SMOOTHING_QUALITIES.indexOf(s.smoothingQuality) + 1 : 0)
  }

  #paint(out: CommandWriter, style: Style): void {
    if (style instanceof CanvasPattern) {
      const { source, repetition, m } = style[PAINT]
      return void out.u8(3).u8(source.kind).u32(source.id).u8(repetition).f32(...m)
    }
    if (style instanceof CanvasGradient) {
      const { kind, coords, stops } = style[PAINT]
      out.u8(kind).f32(...coords).u32(stops.length)
      for (const [offset, rgba] of stops) out.f32(offset, ...rgba)
      return
    }
    out.u8(0).f32(...((typeof style === 'string' && parseColor(style)) || [0, 0, 0, 0]))
  }
}

export class CanvasContext2d extends Context2d {
  drawFocusIfNeeded(): void {}
}
tag(CanvasContext2d, 'CanvasRenderingContext2D')

export class OffscreenContext2d extends Context2d {}
tag(OffscreenContext2d, 'OffscreenCanvasRenderingContext2D')

class CanvasContexts {
  readonly #contexts = new WeakMap<object, Context2d>()
  readonly #dirty = new Set<Context2d>()
  #writer: Context2d | null = null

  context<T extends Context2d>(canvas: CanvasElement, Kind: new (canvas: CanvasElement) => T): T | null {
    const known = this.#contexts.get(canvas)
    if (known) return known as T
    if (!canvasFits(canvas)) {
      tooLarge(canvas)
      return null
    }
    const context = new Kind(canvas)
    this.#contexts.set(canvas, context)
    return context
  }

  has(canvas: CanvasElement): boolean {
    return this.#contexts.has(canvas)
  }

  resized(canvas: CanvasElement): void {
    this.#contexts.get(canvas)?.[RESIZED]()
    canvasVersions.bump(canvas)
  }

  writing(context: Context2d): void {
    if (this.#writer !== context) {
      const last = this.#writer
      if (last && hasCommands(last)) this.#send(last)
      this.#writer = context
    }
    this.#dirty.add(context)
  }

  send(context: Context2d, attached: ArrayBufferView): void {
    const { id, native } = context.canvas[SURFACE]
    native.canvas(id, takeCommands(context), attached)
  }

  #send(context: Context2d): void {
    const bytes = takeCommands(context)
    const { id, native } = context.canvas[SURFACE]
    if (bytes.length) native.canvas(id, bytes)
  }

  flush(): void {
    if (this.#dirty.size === 0) return
    for (const context of this.#dirty) {
      canvasVersions.bump(context.canvas)
      if (hasCommands(context)) this.#send(context)
    }
    this.#dirty.clear()
    this.#writer = null
  }

  pixels(canvas: CanvasElement, sx: number, sy: number, sw: number, sh: number): Uint8Array | null {
    origins.check(canvas, "Failed to execute 'getImageData' on 'CanvasRenderingContext2D': The canvas has been tainted by cross-origin data.")
    this.flush()
    const { id, native } = canvas[SURFACE]
    return native.getImageData(id, sx, sy, sw, sh)
  }

  toDataURL(canvas: CanvasElement, type: string): string {
    origins.check(canvas, "Failed to execute 'toDataURL' on 'HTMLCanvasElement': Tainted canvases may not be exported.")
    this.flush()
    const { id, native } = canvas[SURFACE]
    return native.toDataURL(id, type)
  }

  wipe(canvas: CanvasElement): void {
    const context = this.#contexts.get(canvas)
    if (context) wipeCommand(context)
  }
}

export const canvases = new CanvasContexts()

function canvasLimits(): [number, number] {
  const [side = 0, area = 0] = Array.from(canvasRealm.limits())
  return [side, area]
}

function canvasFits({ width, height }: CanvasElement): boolean {
  const [side, area] = canvasLimits()
  return width <= side && height <= side && width * height <= area
}

function tooLarge({ width, height }: CanvasElement): void {
  const [side, area] = canvasLimits()
  console.warn(`Canvas area exceeds the maximum limit (width * height > ${area}, or a side > ${side}): ${width}x${height} has no bitmap`)
}
