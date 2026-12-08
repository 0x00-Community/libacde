import type { AnimationEventRecord, AnimationEvents, DomNative, FrameTake, Metrics } from '../../src/native.ts'
import { parseColor } from './color.ts'
import { MockTree, NONE, type HNode } from './tree.ts'

export interface Box {
  x: number
  y: number
  width: number
  height: number
}

export class MockDom extends MockTree implements DomNative {
  readonly calls = new Map<string, number>()
  readonly boxes = new Map<number, Box>()
  readonly scroll = new Map<number, { left: number; top: number }>()
  readonly images = new Map<number, number[]>()
  #scrolled: number[] = []
  readonly animationEvents: AnimationEventRecord[] = []
  #loaded: number[] = []
  readonly canvasCommands = new Map<number, Uint8Array[]>()
  media: Record<string, string> = {}

  constructor() {
    super()
    for (const proto of [MockTree.prototype, MockDom.prototype]) {
      for (const name of Object.getOwnPropertyNames(proto)) {
        if (name === 'constructor' || name.startsWith('_')) continue
        const fn = (this as any)[name]
        if (typeof fn !== 'function') continue
        ;(this as any)[name] = (...args: unknown[]) => {
          this.calls.set(name, (this.calls.get(name) ?? 0) + 1)
          return fn.apply(this, args)
        }
      }
    }
  }

  _hidden(node: HNode): boolean {
    for (let n = node; n && n.nodeType === 1; n = n.parentNode) {
      if (n.hasAttribute('hidden') || /display\s*:\s*none/.test(n.getAttribute('style') ?? '')) return true
    }
    return false
  }

  _box(id: number): Box | null {
    const node = this._node(id)
    if (this._root(node) !== this.doc || this._hidden(node)) return null
    return this.boxes.get(id) ?? { x: 0, y: 0, width: 0, height: 0 }
  }

  rect(id: number): Float64Array {
    const b = this._box(id)
    return b ? Float64Array.of(b.x, b.y, b.width, b.height) : new Float64Array(4)
  }
  layoutRect(id: number): Float64Array {
    return this.rect(id)
  }
  svgBBox(_id: number): Float64Array | null {
    return null
  }
  clientRects(id: number): Float64Array {
    const b = this._box(id)
    return b ? Float64Array.of(b.x, b.y, b.width, b.height) : new Float64Array(0)
  }
  metrics(id: number): Metrics | null {
    const b = this._box(id)
    if (!b) return null
    const node = this._node(id)
    const s = this.scroll.get(id) ?? { left: 0, top: 0 }
    const parent = node.parentNode && node.parentNode.nodeType === 1 && node.localName !== 'body' ? this._id(node.parentNode) : NONE
    const pb = parent === NONE ? { x: 0, y: 0 } : (this.boxes.get(parent) ?? { x: 0, y: 0 })
    const content = this.boxes.get(Number(node.getAttribute?.('data-content-of') ?? NaN))
    return {
      offsetLeft: b.x - pb.x, offsetTop: b.y - pb.y, offsetWidth: b.width, offsetHeight: b.height, offsetParent: parent,
      clientLeft: 0, clientTop: 0, clientWidth: b.width, clientHeight: b.height,
      scrollLeft: s.left, scrollTop: s.top, scrollWidth: Math.max(b.width, content?.width ?? 0),
      scrollHeight: Math.max(b.height, Number(node.getAttribute?.('data-scroll-height') ?? 0)),
    }
  }
  scrollbar: [number, number, number] | null = null
  scrollbarAt(): Float64Array {
    return new Float64Array(this.scrollbar ?? [])
  }
  hitTest(x: number, y: number): number {
    const all = this.hitTestAll(x, y)
    return all.length === 0 ? NONE : all[0]!
  }
  hitTestAll(x: number, y: number): Uint32Array {
    const hits: number[] = []
    for (const el of [...this.doc.querySelectorAll('*')]) {
      const id = this._id(el)
      const b = this.boxes.get(id)
      if (b && !this._hidden(el) && x >= b.x && y >= b.y && x < b.x + b.width && y < b.y + b.height) hits.push(id)
    }
    return Uint32Array.from(hits.reverse())
  }
  computedStyle(id: number, pseudo: string, property: string): string {
    const node = this._node(id)
    const style = this.window.getComputedStyle(node, pseudo || undefined)
    const value = style.getPropertyValue(property)
    if (value) return value
    if (/^(margin|padding)-/.test(property)) return '0px'
    if (property === 'width' || property === 'height') {
      const b = this._box(id)
      return b ? `${property === 'width' ? b.width : b.height}px` : 'auto'
    }
    return value
  }
  computedStyleAll(id: number, pseudo: string): string[] {
    const style = this.window.getComputedStyle(this._node(id), pseudo || undefined)
    const out: string[] = []
    for (let i = 0; i < style.length; i++) out.push(style.item(i), style.getPropertyValue(style.item(i)))
    return out
  }
  readonly supported: [string, string][] = []
  cssSupports(condition: string): boolean {
    this.supported.push(['condition', condition])
    return /display:\s*grid/.test(condition)
  }
  inlineStyleEdit(id: number, edits: string[]): string | null {
    const before = serializeStyle(parseStyle(this._node(id).getAttribute('style') ?? ''))
    let text = before
    for (let i = 0; i + 2 < edits.length; i += 3) text = this.styleSet(text, edits[i]!, edits[i + 1]!, edits[i + 2] === '1' ? 1 : 0) ?? text
    return text === before ? null : text
  }
  inlineStyleText(_id: number, text: string): string | null {
    return this.styleText(text)
  }
  styleText(text: string): string {
    return serializeStyle(parseStyle(text))
  }
  styleNames(text: string): string[] {
    return [...parseStyle(text).keys()]
  }
  styleGet(text: string, name: string): string {
    return parseStyle(text).get(name)?.value ?? ''
  }
  stylePriority(text: string, name: string): boolean {
    return !!parseStyle(text).get(name)?.important
  }
  styleSet(text: string, name: string, value: string, important: number): string | null {
    const declarations = parseStyle(text)
    const written = value.trim()
    if (name === 'font') {
      const family = /(?:^|\s)\d[\d.]*(?:px|pt|em|rem|%)(?:\/\S+)?\s+(.+)$/.exec(written)?.[1]
      if (!family) return null
      declarations.set('font-family', { value: family, important: important !== 0 })
      return serializeStyle(declarations)
    }
    if (written === '') declarations.delete(name)
    else declarations.set(name, { value: written, important: important !== 0 })
    return serializeStyle(declarations)
  }
  cssPropertySupported(name: string): boolean {
    return ['color', 'float', 'font-size', 'display', '-webkit-box-orient'].includes(name)
  }
  cssSupportsDeclaration(property: string, value: string): boolean {
    this.supported.push([property, value])
    return property === 'display' && value === 'grid'
  }
  /** CSS Font Loading: bytes starting with "BAD" are no font; added faces by key */
  readonly fontFaces = new Map<number, [string, number, number, number, number]>()
  fontFaceValid(bytes: Uint8Array): boolean {
    return !(bytes[0] === 66 && bytes[1] === 65 && bytes[2] === 68)
  }
  fontFaceAdd(key: number, bytes: Uint8Array, family: string, weight: number, style: number, stretch: number): boolean {
    if (!this.fontFaceValid(bytes)) return false
    this.fontFaces.set(key, [family, bytes.length, weight, style, stretch])
    return true
  }
  fontFaceRemove(key: number): void {
    this.fontFaces.delete(key)
  }
  readonly registered: [string, string, number, number, string][] = []
  cssRegisterProperty(name: string, syntax: string, inherits: number, hasInitial: number, initial: string): number {
    if (!name.startsWith('--')) return 1
    if (this.registered.some(([n]) => n === name)) return 2
    this.registered.push([name, syntax, inherits, hasInitial, initial])
    return 0
  }
  caretRect(_id: number, _offset: number): Float64Array {
    return new Float64Array(4)
  }
  caret: ((x: number, y: number) => { node: number; offset: number } | null) | null = null
  caretFromPoint(x: number, y: number): { node: number; offset: number } | null {
    return this.caret ? this.caret(x, y) : null
  }
  textRects(id: number, _start: number, _end: number): Float64Array {
    const b = this.boxes.get(id)
    return b ? Float64Array.of(b.x, b.y, b.width, b.height) : new Float64Array(0)
  }
  parseColor(color: string): Float64Array | null {
    return parseColor(color)
  }
  sheetRuleCount(id: number): number {
    const node = this._node(id)
    if (node.localName === 'link') return this._root(node) === this.doc && this.sheets.get(id) === 1 ? (this.sheetSources.get(id)?.rules.length ?? 0) : -1
    const sheet = node.sheet
    return this._root(node) === this.doc && sheet ? sheet.cssRules.length : -1
  }
  sheets = new Map<number, number>()
  sheetSources = new Map<number, { url: string; opaque: boolean; serial: number; rules: string[] }>()
  #sheetSerials = 0
  sheetState(id: number): number {
    return this._root(this._node(id)) === this.doc ? (this.sheets.get(id) ?? 3) : 3
  }
  sheetUrl(id: number): string | null {
    return this.sheetRuleCount(id) < 0 ? null : (this.sheetSources.get(id)?.url ?? null)
  }
  sheetOpaque(id: number): boolean {
    return this.sheetRuleCount(id) >= 0 && !!this.sheetSources.get(id)?.opaque
  }
  sheetSerial(id: number): number {
    return this.sheetRuleCount(id) < 0 ? -1 : (this.sheetSources.get(id)?.serial ?? -1)
  }
  _sheet(id: number, state: number, opaque = false, url = new URL(this._node(id).getAttribute('href') ?? '', 'http://acde.local/').href, rules: string[] = []): void {
    this.sheets.set(id, state)
    if (state === 1) this.sheetSources.set(id, { url, opaque, serial: ++this.#sheetSerials, rules })
    if (state === 2) this.sheetSources.delete(id)
    if (state === 1 || state === 2) this.#loaded.push(id)
  }
  sheetRule(id: number, index: number): string {
    if (this._node(id).localName === 'link') return this.sheetSources.get(id)!.rules[index]!
    return this._node(id).sheet.cssRules[index].cssText
  }
  sheetFontFaces(id: number): string[] {
    return Array.from({ length: this.sheetRuleCount(id) }, (_, i) => this.sheetRule(id, i)).filter((text) => /^\s*@font-face\b/i.test(text))
  }
  sheetInsertRule(id: number, rule: string, index: number): number {
    if (!/^[^{}]+\{[^{}]*\}$|^@[^{}]+(\{[\s\S]*\})?;?$/.test(rule.trim())) throw new Error(`SyntaxError: cannot parse '${rule}'`)
    return this._call(() => this._node(id).sheet.insertRule(rule, index))
  }
  sheetDeleteRule(id: number, index: number): void {
    this._call(() => this._node(id).sheet.deleteRule(index))
  }
  sheetDisabled(id: number): boolean {
    return !!this._node(id).sheet?.disabled
  }
  setSheetDisabled(id: number, disabled: boolean): void {
    const sheet = this._node(id).sheet
    if (sheet) sheet.disabled = disabled
  }
  readonly constructedSheets = new Map<number, { text: string; media: string; disabled: boolean; baseUrl: string | null }>()
  readonly adoptedSheets = new Map<number, number[]>()
  constructedSheet(key: number, text: string, media: string, disabled: boolean, baseUrl: string | null): void {
    this.constructedSheets.set(key, { text, media, disabled, baseUrl })
  }
  dropConstructedSheet(key: number): void {
    this.constructedSheets.delete(key)
    for (const [root, keys] of this.adoptedSheets) this.adoptedSheets.set(root, keys.filter((k) => k !== key))
  }
  adoptSheets(root: number, keys: Uint32Array): void {
    const node = this._node(root)
    if (node !== this.doc && node.nodeType !== 1) throw new Error(`NotSupportedError: ${root} is neither the document nor a shadow host`)
    this.adoptedSheets.set(root, [...keys].filter((key) => this.constructedSheets.has(key)))
  }
  matchMedia(query: string): boolean {
    const m = /^\s*\(\s*([a-z-]+)\s*:\s*([a-z0-9-]+)\s*\)\s*$/.exec(query)
    if (m && m[1]! in this.media) return this.media[m[1]!] === m[2]
    const width = /\(\s*(min|max)-width\s*:\s*(\d+)px\s*\)/.exec(query)
    if (width) return width[1] === 'min' ? this.view.width >= Number(width[2]) : this.view.width <= Number(width[2])
    return false
  }

  scrollTo(id: number, left: number, top: number, _smooth: boolean): void {
    const node = this._node(id)
    const b = this.boxes.get(id) ?? { width: 0, height: 0 }
    const maxTop = Math.max(0, Number(node.getAttribute?.('data-scroll-height') ?? 0) - b.height)
    const s = { left: Math.max(0, left), top: Math.min(Math.max(0, top), maxTop) }
    const old = this.scroll.get(id)
    if (old && old.left === s.left && old.top === s.top) return
    this.scroll.set(id, s)
    this.#scrolled.push(id)
  }
  takeScrolled(): Uint32Array {
    const out = Uint32Array.from(new Set(this.#scrolled))
    this.#scrolled = []
    return out
  }
  _scrollNatively(id: number, top: number): void {
    this.scroll.set(id, { left: 0, top })
    this.#scrolled.push(id)
  }

  _loadImage(id: number, src: string): void {
    if (src === '') {
      // as the native side: an empty src is an error at once, without an image
      this.images.set(id, [0, 0, 2])
      this.#loaded.push(id)
      return
    }
    // as the native side: an image it holds stays (and counts as loaded) until the new answer replaces it
    if (this.images.get(id)?.[2] !== 1) this.images.set(id, [0, 0, 0])
    if (/held/.test(src)) return
    setTimeout(() => {
      if (this.freed.has(id)) return
      this.images.set(id, /missing/.test(src) ? [0, 0, 2] : [16, 8, 1])
      this.#loaded.push(id)
    }, 1)
  }
  _dropImage(id: number): void {
    this.images.delete(id)
  }
  _imageDone(id: number, state: number[]): void {
    this.images.set(id, state)
    this.#loaded.push(id)
  }
  readonly cleanImages = new Set<number>()
  readonly cleanPlaceholders = new Set<number>()
  placeholderClean(id: number): boolean {
    return this.cleanPlaceholders.has(id)
  }
  imageOriginClean(id: number): boolean {
    return this.cleanImages.has(id)
  }
  imageState(id: number): Float64Array {
    const node = this._node(id)
    if (node.getAttribute('src') === null) return Float64Array.of(0, 0, 3)
    return Float64Array.from(this.images.get(id) ?? [0, 0, 0])
  }
  readonly openStates = new Map<number, { modal: boolean; open: boolean }>()
  setOpenState(id: number, modal: boolean, open: boolean): void {
    this.openStates.set(id, { modal, open })
  }

  wantAnimationEvents(): void {}

  takeAnimationEvents(): AnimationEvents {
    return { animating: false, events: this.animationEvents.splice(0) }
  }

  dragRegions: Float64Array | null = null

  takeFrame(animationEvents: boolean): FrameTake {
    const regions = this.dragRegions
    this.dragRegions = null
    return { scrolled: this.takeScrolled(), loaded: this.takeLoaded(), animation: animationEvents ? this.takeAnimationEvents() : null, regions }
  }

  takeLoaded(): Uint32Array {
    const out = Uint32Array.from(this.#loaded)
    this.#loaded = []
    return out
  }
  loader: ((id: number, url: string, destination: string, cors: string, served?: boolean, cached?: boolean, preload?: boolean) => void) | null = null
  loads = new Map<number, Uint8Array | null>()
  #sheetLoads = new Map<number, { link: number; url: string }>()
  setLoader(load: ((id: number, url: string, destination: string, cors: string, served?: boolean, cached?: boolean, preload?: boolean) => void) | null): void {
    this.loader = load
  }
  opaqueLoads = new Set<number>()
  loaded(id: number, bytes: Uint8Array | null, opaque: boolean): void {
    this.loads.set(id, bytes && bytes.slice())
    if (opaque) this.opaqueLoads.add(id)
    const sheet = this.#sheetLoads.get(id)
    if (sheet) this._sheet(sheet.link, bytes ? 1 : 2, opaque, sheet.url)
  }
  _fetchSheet(link: number, url: string, cors = ''): void {
    const id = 1000 + this.#sheetLoads.size
    this.#sheetLoads.set(id, { link, url })
    this.sheets.set(link, 0)
    this.loader!(id, url, 'style', cors)
  }
  _preload(link: number, url: string, destination: string): void {
    const id = 1000 + this.#sheetLoads.size
    this.#sheetLoads.set(id, { link, url })
    this.sheets.set(link, 0)
    this.loader!(id, url, destination, '', false, false, true)
  }
  canvas(id: number, commands: Uint8Array, attached?: ArrayBufferView): void {
    this._node(id)
    const list = this.canvasCommands.get(id) ?? []
    list.push(commands.slice())
    if (attached) list.push(new Uint8Array(attached.buffer, attached.byteOffset, attached.byteLength).slice())
    this.canvasCommands.set(id, list)
  }
  measureText(_id: number, _font: string, text: string): Float64Array {
    return Float64Array.of(text.length * 6, 0, text.length * 6, 8, 2, 9, 3)
  }
  toDataURL(_id: number, _type: string): string {
    return 'data:image/png;base64,iVBORw0KGgo='
  }
  getImageData(_id: number, _x: number, _y: number, width: number, height: number): Uint8Array {
    return new Uint8Array(Math.abs(width * height * 4))
  }
  canvasLimits(): Float64Array {
    return Float64Array.of(16384, 268435456)
  }
  capture(): null {
    return null
  }

  setPanel(): void {}

}

type StyleDeclarations = Map<string, { value: string; important: boolean }>

function serializeStyle(declarations: StyleDeclarations): string {
  return [...declarations].map(([name, { value, important }]) => `${name}: ${value}${important ? ' !important' : ''};`).join(' ')
}

function parseStyle(text: string): StyleDeclarations {
  const declarations: StyleDeclarations = new Map()
  let depth = 0, quote = '', start = 0
  const take = (end: number) => {
    const part = text.slice(start, end)
    start = end + 1
    const colon = part.indexOf(':')
    if (colon < 0) return
    const name = part.slice(0, colon).trim()
    let value = part.slice(colon + 1).trim()
    const important = /!\s*important$/i.test(value)
    if (important) value = value.replace(/!\s*important$/i, '').trim()
    if (name && value) {
      const key = name.startsWith('--') ? name : name.toLowerCase()
      declarations.delete(key)
      declarations.set(key, { value, important })
    }
  }
  for (let i = 0; i < text.length; i++) {
    const c = text[i]!
    if (quote) {
      if (c === '\\') i++
      else if (c === quote) quote = ''
    } else if (c === '"' || c === "'") quote = c
    else if (c === '(' || c === '[') depth++
    else if (c === ')' || c === ']') depth = Math.max(0, depth - 1)
    else if (c === ';' && depth === 0) take(i)
  }
  take(text.length)
  return declarations
}
