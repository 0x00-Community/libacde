import { hostTime } from '@acde/dom'
import type { DomNative, WebInternals } from '@acde/dom'
import { InputMethod } from './ime'
import type { ClipboardBytes, Shell } from './native'
import type { HandOver } from './pagecalls'

type Field = HTMLInputElement | HTMLTextAreaElement

export interface TextInputState {
  readonly text: string
  readonly cursor: number
  readonly anchor: number
  readonly secret: boolean
  readonly purpose: number
  readonly hints: number
  readonly rect: { x: number; y: number; width: number; height: number }
}

const PURPOSE = { normal: 0, digits: 2, number: 3, phone: 4, url: 5, email: 6, password: 8, pin: 9, date: 10, time: 11, datetime: 12 } as const
const HINT = { spellcheck: 0x2, hidden: 0x40, sensitive: 0x80, multiline: 0x200 } as const

export class TextEntry {
  readonly #window: Window & typeof globalThis
  readonly #document: Document
  readonly #page: WebInternals
  readonly #dom: DomNative
  #shell: Shell | null = null
  handOver: HandOver | null = null
  #ime: InputMethod | null = null
  #reported: Element | null = null
  #last: TextInputState | null = null
  #checked = 0
  static readonly RECHECK_MS = 100
  static readonly SECRET_AUTOCOMPLETE = new Set(['current-password', 'new-password', 'one-time-code'])
  #inactive = false
  #reportQueued = false
  #composing: Element | null = null
  #preedit: HTMLElement | null = null
  #placeholder: { field: Element; value: string } | null = null
  readonly #editing: WebInternals['editing']

  constructor(page: WebInternals, dom: DomNative) {
    this.#window = page.window as unknown as Window & typeof globalThis
    this.#document = page.document as unknown as Document
    this.#page = page
    this.#dom = dom
    this.#editing = page.editing
    page.input.composing = () => this.#composing !== null
    for (const type of ['focusin', 'focusout']) this.#document.addEventListener(type, () => this.#reportSoon(), true)
  }

  #reportSoon(): void {
    if (this.#reportQueued) return
    this.#reportQueued = true
    void Promise.resolve().then(() => {
      this.#reportQueued = false
      this.report()
    })
  }

  attachIme(ime: InputMethod): void {
    this.#ime = ime
  }

  close(): void {
    this.#ime?.close()
  }

  attach(shell: Shell): void {
    this.#shell = shell
    this.#ime ??= InputMethod.of(shell)
    this.#page.env.clipboard = {
      writeText: async (text: string) => this.#write([TextEntry.#text(String(text))]),
      readText: async () => TextEntry.#decode(await this.#read(TextEntry.TEXT)),
      types: () => this.#types(),
      read: (type: string) => this.#read(type),
      write: async (entries) => this.#write(entries),
    }
  }

  static readonly TEXT = 'text/plain'
  static readonly PNG = 'image/png'
  static readonly URI_LIST = 'text/uri-list'

  static #text(text: string, type = TextEntry.TEXT): ClipboardBytes {
    return { type, data: new globalThis.TextEncoder().encode(text) }
  }

  static #decode(data: Uint8Array | null): string {
    return data ? new globalThis.TextDecoder().decode(data) : ''
  }

  static #quiet(error: unknown): void {
    const { code, name } = (typeof error === 'object' && error !== null ? error : {}) as { code?: unknown; name?: unknown }
    if (code !== 'NotAllowedError' && name !== 'NotAllowedError') throw error
  }

  static #refused(error: unknown): boolean {
    return typeof error === 'object' && error !== null && (error as { code?: unknown }).code === 'NotAllowedError'
  }

  #denied(error: unknown, what: 'Read' | 'Write'): unknown {
    return TextEntry.#refused(error) ? new this.#window.DOMException(`${what} permission denied.`, 'NotAllowedError') : error
  }

  #write(entries: readonly ClipboardBytes[]): void {
    try {
      this.#shell?.setClipboard(entries)
    } catch (error) {
      throw this.#denied(error, 'Write')
    }
  }

  async #read(type: string): Promise<Uint8Array | null> {
    try {
      return (await this.#shell?.readClipboard(type)) ?? null
    } catch (error) {
      throw this.#denied(error, 'Read')
    }
  }

  async #types(): Promise<string[]> {
    try {
      return (await this.#shell?.clipboardTypes()) ?? []
    } catch (error) {
      throw this.#denied(error, 'Read')
    }
  }

  async #pasted(data: DataTransfer): Promise<void> {
    const types = await this.#types()
    for (const type of types.includes(TextEntry.TEXT) ? types : [TextEntry.TEXT, ...types]) {
      const bytes = await this.#read(type)
      if (!bytes) continue
      if (type === TextEntry.PNG) data.items.add(new this.#window.File([bytes as Uint8Array<ArrayBuffer>], 'image.png', { type }) as never)
      else data.setData(type, TextEntry.#decode(bytes))
    }
    for (const { handle, file } of (await this.handOver?.pasted()) ?? []) this.#page.handles.transfer(data, file, handle)
  }

  async clipboard(target: Element, key: 'c' | 'x' | 'v'): Promise<void> {
    const data = new this.#window.DataTransfer()
    const type = key === 'c' ? 'copy' : key === 'x' ? 'cut' : 'paste'
    if (type !== 'paste' && TextEntry.secret(target)) return
    if (type === 'paste') await this.#pasted(data as never).catch((error: unknown) => TextEntry.#quiet(error))
    const event = new this.#window.ClipboardEvent(type, { bubbles: true, cancelable: true, composed: true, clipboardData: data } as never)
    const handled = !target.dispatchEvent(event as unknown as Event)
    if (type === 'paste') {
      const text = data.getData('text/plain')
      if (!handled && text) this.#editing.insertText(target as never, text, 'insertFromPaste')
      return
    }
    const text = handled ? data.getData('text/plain') : this.#editing.selectedText(target as never)
    const uris = handled ? data.getData(TextEntry.URI_LIST) : ''
    const entries = [...(text ? [TextEntry.#text(text)] : []), ...(uris ? [TextEntry.#text(uris, TextEntry.URI_LIST)] : [])]
    const files = handled ? this.#page.handles.outgoing(data) : []
    try {
      if (entries.length || files.length) this.#shell?.setClipboard(entries, files)
    } catch (error) {
      TextEntry.#quiet(error)
    }
    if (type === 'cut' && !handled && text) this.#editing.insertText(target as never, '', 'deleteByCut')
  }

  active(): Element {
    let element = this.#document.activeElement
    while (element?.shadowRoot?.activeElement) element = element.shadowRoot.activeElement
    return element ?? this.#document.body
  }

  set surfaceActive(active: boolean) {
    if (this.#inactive === !active) return
    this.#inactive = !active
    if (!active && this.#reported) this.#ime?.blur()
    if (!active) this.#showPreedit(null, '')
    this.#reported = null
    this.#last = null
    if (active) this.#reportSoon()
  }

  report(): void {
    if (!this.#ime || this.#inactive) return
    const target = this.active()
    const editable = this.#editable(target) ? target : null
    if (!editable) {
      if (this.#reported) this.#ime.blur()
      this.#reported = null
      this.#showPreedit(null, '')
      this.#last = null
      return
    }
    const { text, cursor, anchor } = this.#contents(editable)
    const secret = TextEntry.secret(editable)
    const { purpose, hints } = TextEntry.contentType(editable, secret)
    const last = editable === this.#reported ? this.#last : null
    const same = !!last && last.text === text && last.cursor === cursor && last.anchor === anchor && last.secret === secret
      && last.purpose === purpose && last.hints === hints
    const now = hostTime.now()
    if (same && now - this.#checked < TextEntry.RECHECK_MS) return
    const rect = this.#caretRect(editable)
    this.#checked = now
    if (same && last.rect.x === rect.x && last.rect.y === rect.y && last.rect.width === rect.width && last.rect.height === rect.height) return
    this.#reported = editable
    this.#last = { text, cursor, anchor, secret, purpose, hints, rect }
    this.#ime.focus(this.#last)
  }

  preedit(text: string): void {
    const target = this.active()
    if (!this.#editable(target) || TextEntry.secret(target)) return
    if (!text && this.#composing !== target) return
    if (this.#composing !== target) {
      this.#composing = target
      this.#fire(target, 'compositionstart', '')
    }
    this.#fire(target, 'compositionupdate', text)
    this.#showPreedit(target, text)
    if (!text) this.#endComposition('')
  }

  commit(text: string): void {
    const target = this.active()
    if (!this.#composing) {
      if (text) this.#editing.insertText(target as never, text, 'insertText')
      return
    }
    if (text) this.#editing.insertText(target as never, text, 'insertCompositionText')
    this.#endComposition(text)
  }

  deleteSurrounding(beforeBytes: number, afterBytes: number): void {
    const last = this.#last
    if (!last) return
    const before = TextEntry.#units(last.text.slice(0, last.cursor), beforeBytes, true)
    const after = TextEntry.#units(last.text.slice(last.cursor), afterBytes, false)
    const target = this.active()
    if (this.#field(target)) {
      this.#editing.deleteSurrounding(target as never, -before, before + after)
      return
    }
    const selection = this.#selection()
    if (!selection?.focusNode || !(before + after)) return
    const { start, end } = new EditorText(target, SURROUNDING_LIMIT).span({ node: selection.focusNode, offset: selection.focusOffset }, before, after)
    selection.setBaseAndExtent(start.node, start.offset, end.node, end.offset)
    this.#editing.deleteText(target as never, false)
  }

  static #units(text: string, bytes: number, fromEnd: boolean): number {
    const chars = [...text]
    let units = 0
    let left = bytes
    for (const char of fromEnd ? chars.reverse() : chars) {
      if (left <= 0) break
      left -= new globalThis.TextEncoder().encode(char).length
      units += char.length
    }
    return units
  }

  static contentType(target: Element, secret: boolean): { purpose: number; hints: number } {
    const multiline = target.localName === 'input' ? 0 : HINT.multiline
    const spellcheck = target.getAttribute('spellcheck') === 'false' ? 0 : HINT.spellcheck
    if (secret) {
      const pin = (target.getAttribute('autocomplete') ?? '').toLowerCase().split(/\s+/).includes('one-time-code')
      return { purpose: pin ? PURPOSE.pin : PURPOSE.password, hints: HINT.hidden | HINT.sensitive }
    }
    const mode = (target.getAttribute('inputmode') ?? '').toLowerCase()
    const byMode: Record<string, number> = { numeric: PURPOSE.digits, decimal: PURPOSE.number, tel: PURPOSE.phone, email: PURPOSE.email, url: PURPOSE.url }
    const type = target.localName === 'input' ? (target as HTMLInputElement).type : ''
    const byType: Record<string, number> = {
      email: PURPOSE.email, url: PURPOSE.url, tel: PURPOSE.phone, number: PURPOSE.number,
      date: PURPOSE.date, time: PURPOSE.time, 'datetime-local': PURPOSE.datetime,
    }
    const purpose = byMode[mode] ?? byType[type] ?? PURPOSE.normal
    return { purpose, hints: (purpose === PURPOSE.normal ? spellcheck : 0) | multiline }
  }

  static secret(target: Element): boolean {
    if (target.localName === 'input' && (target as HTMLInputElement).type === 'password') return true
    if (target.localName !== 'input' && target.localName !== 'textarea') return false
    return (target.getAttribute('autocomplete') ?? '').toLowerCase().split(/\s+/).some((token) => TextEntry.SECRET_AUTOCOMPLETE.has(token))
  }

  #fire(target: Element, type: string, data: string): void {
    target.dispatchEvent(new this.#window.CompositionEvent(type, { bubbles: true, cancelable: type === 'compositionstart', composed: true, data } as never) as unknown as Event)
  }

  #endComposition(data: string): void {
    const target = this.#composing
    this.#composing = null
    this.#showPreedit(null, '')
    if (target) this.#fire(target, 'compositionend', data)
  }

  #showPreedit(target: Element | null, text: string): void {
    if (this.#placeholder && (this.#placeholder.field !== target || !text)) {
      if (this.#placeholder.field.getAttribute('placeholder') === null) this.#placeholder.field.setAttribute('placeholder', this.#placeholder.value)
      this.#placeholder = null
    }
    if (!target || !text) {
      this.#preedit?.remove()
      this.#preedit = null
      return
    }
    const placeholder = this.#field(target) ? target.getAttribute('placeholder') : null
    if (placeholder !== null && !this.#placeholder) {
      this.#placeholder = { field: target, value: placeholder }
      target.removeAttribute('placeholder')
    }
    const rect = this.#caretRect(target)
    this.#preedit ??= this.#document.createElement('span')
    this.#preedit.textContent = text
    const place = `position:fixed;left:${rect.x}px;top:${rect.y}px;height:${rect.height}px;line-height:${rect.height}px`
    const look = 'z-index:2147483647;text-decoration:underline;background:Canvas;color:CanvasText;pointer-events:none;white-space:pre'
    this.#preedit.setAttribute('style', `${place};${look}`)
    if (this.#preedit.parentNode !== this.#document.body) this.#document.body.append(this.#preedit)
  }

  #contents(editable: Element): Surrounding {
    const field = this.#field(editable)
    if (field) {
      const cursor = field.selectionEnd ?? field.value.length
      return { text: field.value, cursor, anchor: field.selectionStart ?? cursor }
    }
    const selection = this.#selection()
    if (!selection?.focusNode) return { text: '', cursor: 0, anchor: 0 }
    const focus = { node: selection.focusNode, offset: selection.focusOffset }
    const anchor = selection.anchorNode ? { node: selection.anchorNode, offset: selection.anchorOffset } : focus
    return surrounding(editable, focus, anchor)
  }

  #caretRect(target: Element): { x: number; y: number; width: number; height: number } {
    const field = this.#field(target)
    const focus = field ? null : this.#focus()
    const point = field ? { node: field as Node, offset: field.selectionEnd ?? field.value.length } : focus && textPoint(focus)
    const id = point ? this.#page.idOf(point.node) : -1
    try {
      const caret = point && id >= 0 ? this.#dom.caretRect(id, point.offset) : null
      if (caret && caret[3]! > 0) return { x: caret[0]!, y: caret[1]!, width: caret[2]!, height: caret[3]! }
      const line = focus && (focus.node.nodeType === 1 ? focus.node : focus.node.parentNode)
      const box = this.#page.idOf(line ?? target)
      if (box >= 0) {
        const [x = 0, y = 0, , height = 0] = this.#dom.rect(box)
        return { x, y, width: 1, height: Math.min(height, 24) || 20 }
      }
    } catch {
    }
    return { x: 0, y: 0, width: 1, height: 20 }
  }

  #selection(): Selection | null {
    const root = this.active().getRootNode() as Document | (ShadowRoot & { getSelection?: () => Selection | null })
    return (root as { getSelection?: () => Selection | null }).getSelection?.() ?? this.#document.getSelection()
  }

  #focus(): Boundary | null {
    const selection = this.#selection()
    return selection?.focusNode ? { node: selection.focusNode, offset: selection.focusOffset } : null
  }

  #field(target: Element): Field | null {
    return this.#editing.textField(target as never) as unknown as Field | null
  }

  #editable(target: Element): boolean {
    return !!this.#field(target) || this.#editing.editable(target as never)
  }
}

export interface Boundary {
  readonly node: Node
  readonly offset: number
}

export interface Surrounding {
  readonly text: string
  readonly cursor: number
  readonly anchor: number
}

const BLOCKS = new Set([
  'address', 'article', 'aside', 'blockquote', 'dd', 'div', 'dl', 'dt', 'fieldset', 'figcaption', 'figure', 'footer', 'form',
  'h1', 'h2', 'h3', 'h4', 'h5', 'h6', 'header', 'hr', 'li', 'main', 'nav', 'ol', 'p', 'pre', 'section', 'table', 'tr', 'ul',
])

export const SURROUNDING_LIMIT = 4000

export function textPoint(point: Boundary): { node: Text; offset: number } | null {
  if (point.node.nodeType === 3) return { node: point.node as Text, offset: point.offset }
  const children = point.node.childNodes
  const before = edgeText(children[point.offset - 1], true)
  if (before) return { node: before, offset: before.data.length }
  const after = edgeText(children[point.offset], false)
  return after ? { node: after, offset: 0 } : null
}

function edgeText(node: Node | undefined, last: boolean): Text | null {
  if (!node) return null
  if (node.nodeType === 3) return node as Text
  const children = [...node.childNodes]
  for (const child of last ? children.reverse() : children) {
    const text = edgeText(child, last)
    if (text) return text
  }
  return null
}

export function surrounding(root: Node, focus: Boundary, anchor: Boundary, limit = SURROUNDING_LIMIT): Surrounding {
  return new EditorText(root, limit).around(focus, anchor)
}

interface Step {
  readonly kind: 'enter' | 'text' | 'exit'
  readonly node: Node
}

const SOFT = Symbol('a line break unless one is there already')
const MARK = Symbol('the anchor')
type Piece = string | typeof SOFT | typeof MARK

interface Rendered {
  readonly text: string
  readonly mark: number | null
}

class EditorText {
  readonly #root: Node
  readonly #limit: number

  constructor(root: Node, limit: number) {
    this.#root = root
    this.#limit = limit
  }

  around(focus: Boundary, anchor: Boundary): Surrounding {
    const other = anchor.node === focus.node && anchor.offset === focus.offset ? null : anchor
    const [back, start] = this.#collect(focus, other, false)
    const before = EditorText.#render(back.reverse(), start ? null : 'x')
    const [ahead] = this.#collect(focus, other, true)
    const after = EditorText.#render(ahead, before.text || (start ? null : 'x'))
    const cut = Math.max(0, before.text.length - this.#limit)
    const text = before.text.slice(cut) + after.text.slice(0, this.#limit)
    const cursor = before.text.length - cut
    if (!other) return { text, cursor, anchor: cursor }
    if (before.mark !== null) return { text, cursor, anchor: Math.max(0, before.mark - cut) }
    if (after.mark !== null) return { text, cursor, anchor: Math.min(cursor + after.mark, text.length) }
    return { text, cursor, anchor: focus.node.compareDocumentPosition(anchor.node) & 2 ? 0 : text.length }
  }

  span(focus: Boundary, before: number, after: number): { start: Boundary; end: Boundary } {
    return { start: this.#reach(focus, before, false), end: this.#reach(focus, after, true) }
  }

  #reach(focus: Boundary, units: number, forward: boolean): Boundary {
    if (focus.node.nodeType === 3) {
      const text = focus.node as Text
      const room = forward ? text.data.length - focus.offset : focus.offset
      if (units <= room) return { node: text, offset: focus.offset + (forward ? units : -units) }
      return this.#walk(this.#step({ kind: 'text', node: text }, forward), units - room, forward)
    }
    if (!units) return focus
    const at = EditorText.#stepAt(focus)
    return this.#walk(forward ? at : this.#previous(at), units, forward)
  }

  #walk(from: Step | null, units: number, forward: boolean): Boundary {
    let left = units
    for (let step = from; step; step = this.#step(step, forward)) {
      const landed = this.#land(step, left, forward)
      if (typeof landed !== 'number') return landed
      left = landed
    }
    return { node: this.#root, offset: forward ? this.#root.childNodes.length : 0 }
  }

  #land(step: Step, left: number, forward: boolean): Boundary | number {
    if (step.kind === 'text') {
      const length = (step.node as Text).data.length
      return left <= length ? { node: step.node, offset: forward ? left : length - left } : left - length
    }
    if (!this.#pieces(step, null).length) return left
    if (left > 1) return left - 1
    return forward ? EditorText.#boundaryAfter(step) : EditorText.#boundaryBefore(step)
  }

  #step(step: Step, forward: boolean): Step | null {
    return forward ? this.#next(step) : this.#previous(step)
  }

  static #boundaryBefore(step: Step): Boundary {
    if (step.kind === 'exit') return { node: step.node, offset: step.node.childNodes.length }
    return { node: step.node.parentNode!, offset: EditorText.#index(step.node) }
  }

  static #boundaryAfter(step: Step): Boundary {
    if (step.kind === 'enter') return { node: step.node, offset: 0 }
    return { node: step.node.parentNode!, offset: EditorText.#index(step.node) + 1 }
  }

  static #index(node: Node): number {
    return Array.prototype.indexOf.call(node.parentNode!.childNodes, node)
  }

  #collect(focus: Boundary, anchor: Boundary | null, forward: boolean): [Piece[], boolean] {
    const pieces: Piece[] = []
    let count = 0
    const add = (more: Piece[]) => {
      for (const piece of forward ? more : more.reverse()) {
        pieces.push(piece)
        count += typeof piece === 'string' ? piece.length : piece === SOFT ? 1 : 0
      }
    }
    let step: Step | null
    if (focus.node.nodeType === 3) {
      const node = focus.node as Text
      add(this.#textPieces(node, anchor, forward ? focus.offset : 0, forward ? node.data.length : focus.offset))
      step = this.#step({ kind: 'text', node }, forward)
    } else {
      const at = EditorText.#stepAt(focus)
      step = forward ? at : this.#previous(at)
    }
    while (step && count < this.#limit) {
      add(this.#pieces(step, anchor))
      step = this.#step(step, forward)
    }
    return [pieces, !step]
  }

  #pieces(step: Step, anchor: Boundary | null): Piece[] {
    const marked = !!anchor && anchor.node.nodeType !== 3 && EditorText.#same(EditorText.#stepAt(anchor), step)
    const own = (): Piece[] => {
      if (step.kind === 'text') return this.#textPieces(step.node as Text, anchor, 0, (step.node as Text).data.length)
      if (step.kind === 'exit' || step.node === this.#root) return []
      const name = (step.node as Element).localName
      return name === 'br' ? ['\n'] : BLOCKS.has(name) ? [SOFT] : []
    }
    return marked ? [MARK, ...own()] : own()
  }

  #textPieces(node: Text, anchor: Boundary | null, from: number, to: number): Piece[] {
    const data = node.data
    if (anchor?.node !== node || anchor.offset < from || anchor.offset > to) return [data.slice(from, to)]
    return [data.slice(from, anchor.offset), MARK, data.slice(anchor.offset, to)]
  }

  static #render(pieces: Piece[], context: string | null): Rendered {
    let text = ''
    let mark: number | null = null
    for (const piece of pieces) {
      if (piece === MARK) mark = text.length
      else if (piece !== SOFT) text += piece
      else if (!(text || context || '').endsWith('\n') && (text || context)) text += '\n'
    }
    return { text, mark }
  }

  static #stepAt(point: Boundary): Step {
    const child = point.node.childNodes[point.offset]
    return child ? EditorText.#first(child) : { kind: 'exit', node: point.node }
  }

  static #first(node: Node): Step {
    return { kind: node.nodeType === 3 ? 'text' : 'enter', node }
  }

  static #last(node: Node): Step {
    return { kind: node.nodeType === 3 ? 'text' : 'exit', node }
  }

  static #same(a: Step, b: Step): boolean {
    return a.kind === b.kind && a.node === b.node
  }

  #next(step: Step): Step | null {
    if (step.kind === 'enter') return step.node.firstChild ? EditorText.#first(step.node.firstChild) : { kind: 'exit', node: step.node }
    if (step.node === this.#root) return null
    if (step.node.nextSibling) return EditorText.#first(step.node.nextSibling)
    return step.node.parentNode ? { kind: 'exit', node: step.node.parentNode } : null
  }

  #previous(step: Step): Step | null {
    if (step.kind === 'exit') return step.node.lastChild ? EditorText.#last(step.node.lastChild) : { kind: 'enter', node: step.node }
    if (step.node === this.#root) return null
    if (step.node.previousSibling) return EditorText.#last(step.node.previousSibling)
    return step.node.parentNode ? { kind: 'enter', node: step.node.parentNode } : null
  }
}
