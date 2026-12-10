import { agentInput, hostTime } from '@acde/dom'
import type { DomNative, WebInternals } from '@acde/dom'
import type { Host } from '../host'

export interface PageNode {
  readonly id: number
  readonly role: string
  readonly name?: string
  readonly value?: string
  readonly states?: readonly string[]
  readonly level?: number
  readonly rect: readonly [number, number, number, number]
  readonly more?: number
  readonly children?: readonly PageNode[]
}

export interface PageTree {
  readonly hidden: number
  readonly truncated: boolean
  readonly nodes: readonly PageNode[]
  readonly width: number
  readonly height: number
}

export interface PageMatch extends PageNode {
  readonly tag: string
  readonly visible: boolean
  readonly attributes?: Readonly<Record<string, string | null>>
}

export interface PageQuery {
  readonly count: number
  readonly nodes: readonly PageMatch[]
}

export type PagePoint = { readonly x: number; readonly y: number } | { readonly error: string }

export type PageHit =
  | { readonly decoration: true }
  | { readonly outside: true }
  | { readonly target: PageMatch | null; readonly chain: readonly PageMatch[]; readonly through: readonly PageMatch[] }

type Field = HTMLInputElement | HTMLTextAreaElement

export class PageInspect {
  static readonly LIMIT = 600
  static readonly SET_VALUE: ReadonlySet<string> = new Set(['color', 'date', 'time', 'datetime-local', 'month', 'range', 'week'])
  static readonly TYPE_INTO: ReadonlySet<string> = new Set(['', 'email', 'number', 'password', 'search', 'tel', 'text', 'url'])

  constructor(
    readonly page: WebInternals,
    readonly dom: DomNative,
    readonly host: Host,
    readonly offset: () => readonly [number, number],
  ) {}

  serve(method: string, args: unknown[]): unknown {
    switch (method) {
      case 'tree':
        return this.tree(Number(args[0] ?? -1), Number(args[1] ?? PageInspect.LIMIT), args[2] === true, args[3] === true)
      case 'query':
        return this.query(String(args[0] ?? ''), Number(args[1] ?? -1), Number(args[2] ?? PageInspect.LIMIT), Array.isArray(args[3]) ? args[3].map(String) : [])
      case 'point':
        return this.point(Number(args[0]))
      case 'type':
        return agentInput(PageInspect.#token(args[3]), () => this.type(Number(args[0]), String(args[1] ?? ''), args[2] === true))
      case 'keys':
        return this.host.agentKeys(PageInspect.#chords(args[0]), PageInspect.#token(args[1]))
      case 'focus':
        return this.focus(Number(args[0]))
      case 'select':
        return this.select(Number(args[0]), Array.isArray(args[1]) ? args[1].map(String) : [])
      case 'settle':
        return this.settle(Number(args[0]) || 200, Number(args[1]) || 3000)
      case 'offset':
        return [this.offset()[0], this.offset()[1], this.host.zoom]
      case 'text':
        return this.host.insertText(String(args[0] ?? ''))
      case 'guarded':
        return this.guarded(String(args[0] ?? ''), Number(args[1] ?? -1), String(args[2] ?? 'none'))
      case 'hit':
        return this.hit(Number(args[0]), Number(args[1]))
      default:
        throw new Error(`inspect has no ${method}`)
    }
  }

  tree(root: number, limit: number, offscreen = false, invisible = false): PageTree {
    if (!this.dom.semantics) throw new Error('this acde has no semantics')
    const parsed = JSON.parse(this.dom.semantics(root < 0 ? -1 : root, limit, offscreen, invisible)) as Omit<PageTree, 'width' | 'height'>
    const window = this.page.window as unknown as Window
    return { ...parsed, nodes: parsed.nodes.map((n) => this.#moved(n)), width: window.innerWidth, height: window.innerHeight }
  }

  query(selector: string, within: number, limit: number, attributes: readonly string[] = []): PageQuery {
    if (!this.dom.semantics) throw new Error('this acde has no semantics')
    const document = this.page.document as unknown as Document
    const root: ParentNode | null = within >= 0 ? this.#element(within) : document
    if (!root) throw new Error(PageInspect.#gone(within))
    let found: Element[]
    try {
      found = [...root.querySelectorAll(selector)]
    } catch (error) {
      throw new Error(`bad selector ${JSON.stringify(selector)}: ${(error as Error)?.message ?? error}`)
    }
    return {
      count: found.length,
      nodes: found.slice(0, Math.max(1, limit)).map((element) => {
        const match = this.#match(element)
        return attributes.length ? { ...match, attributes: Object.fromEntries(attributes.map((name) => [name, element.getAttribute(name)])) } : match
      }),
    }
  }

  #match(element: Element): PageMatch {
    const id = this.page.idOf(element)
    const tree = JSON.parse(this.dom.semantics!(id, 1, true, true)) as { nodes: PageNode[] }
    const own = tree.nodes.length === 1 && tree.nodes[0]!.id === id ? tree.nodes[0]! : null
    const box = element.getBoundingClientRect()
    const style = (this.page.window as unknown as Window).getComputedStyle(element)
    const visible = box.width > 0 && box.height > 0 && style.visibility !== 'hidden' && style.display !== 'none' && Number(style.opacity || '1') > 0
    const rect: [number, number, number, number] = [Math.round(box.left), Math.round(box.top), Math.round(box.width), Math.round(box.height)]
    const text = (element.getAttribute('aria-label') || element.getAttribute('title') || element.textContent || '').replace(/\s+/g, ' ').trim()
    const base: PageNode = own
      ? (({ children: _children, more: _more, ...kept }) => ({ ...kept, rect }))(own)
      : { id, role: 'generic', ...(text && { name: text.length > 120 ? `${text.slice(0, 120)}…` : text }), rect }
    return { ...this.#moved(base), tag: element.localName, visible }
  }

  #moved(node: PageNode): PageNode {
    const [dx, dy] = this.offset()
    const z = this.host.zoom
    if (!dx && !dy && z === 1) return node
    return {
      ...node,
      rect: [node.rect[0] * z + dx, node.rect[1] * z + dy, node.rect[2] * z, node.rect[3] * z],
      ...(node.children ? { children: node.children.map((c) => this.#moved(c)) } : {}),
    }
  }

  point(id: number): PagePoint {
    const element = this.#element(id)
    if (!element) return { error: PageInspect.#gone(id) }
    const window = this.page.window as unknown as Window
    const row = this.dom.pickerOptionRect(id)
    if (row) return this.#windowPoint(row[0]! + row[2]! / 2, row[1]! + row[3]! / 2)
    let rect = this.#rect(element)
    if (!rect || !element.checkVisibility({ visibilityProperty: true })) return { error: 'the element is not displayed' }
    const inside = (r: DOMRect) => r.right > 0 && r.bottom > 0 && r.left < window.innerWidth && r.top < window.innerHeight
    if (!inside(rect) || !this.#hits(element, rect)) {
      element.scrollIntoView({ block: 'center', inline: 'center' })
      rect = this.#rect(element)
      if (!rect) return { error: 'the element is not displayed' }
    }
    const left = Math.max(rect.left, 0)
    const top = Math.max(rect.top, 0)
    const right = Math.min(rect.right, window.innerWidth)
    const bottom = Math.min(rect.bottom, window.innerHeight)
    if (right <= left || bottom <= top) return { error: 'the element is outside the visible area' }
    const points: [number, number][] = [
      [(left + right) / 2, (top + bottom) / 2],
      [left + (right - left) * 0.25, (top + bottom) / 2],
      [left + (right - left) * 0.75, (top + bottom) / 2],
      [(left + right) / 2, top + (bottom - top) * 0.25],
      [(left + right) / 2, top + (bottom - top) * 0.75],
      [left + 2, top + 2],
    ]
    let covered = -1
    for (const [x, y] of points) {
      const hit = this.dom.hitTest(x, y)
      if (hit < 0) continue
      if (this.#within(hit, element)) return this.#windowPoint(x, y)
      covered = hit
    }
    if (covered < 0) return this.#windowPoint(points[0]![0], points[0]![1])
    return { error: `covered by another element: ${this.#describe(covered)}` }
  }

  guarded(selector: string, id: number, how: string): string | null {
    const matches = (element: Element | null | undefined) => {
      if (!element) return false
      try {
        return element.closest(selector) !== null
      } catch {
        return true
      }
    }
    if (id >= 0 && matches(this.#element(id))) return 'this element'
    if (how === 'pointer' && matches(this.#under(id))) return 'the element under the pointer'
    const focused = (this.page.document as unknown as Document).activeElement
    if (how === 'keyboard' && id < 0 && matches(focused)) return 'the focused element'
    return null
  }

  hit(x: number, y: number): PageHit {
    const window = this.page.window as unknown as Window
    const [px, py] = [(x - this.offset()[0]) / this.host.zoom, (y - this.offset()[1]) / this.host.zoom]
    if (px < 0 || py < 0) return { decoration: true }
    if (px >= window.innerWidth || py >= window.innerHeight) return { outside: true }
    const id = this.dom.hitTest(px, py)
    const target = id < 0 ? null : this.#element(id)
    const chain: PageMatch[] = []
    for (let e = target?.parentElement ?? null; e; e = e.parentElement) chain.push(this.#match(e))
    return { target: target && this.#match(target), chain, through: this.#through(px, py, target).map((e) => this.#match(e)) }
  }

  #through(x: number, y: number, target: Element | null): Element[] {
    const window = this.page.window as unknown as Window
    const document = this.page.document as unknown as Document
    const covers = (e: Element) => {
      if (target && e.contains(target)) return false
      const r = e.getBoundingClientRect()
      return r.width > 0 && r.height > 0 && x >= r.left && x < r.right && y >= r.top && y < r.bottom
    }
    const none = [...document.querySelectorAll('*')].filter((e) => covers(e) && window.getComputedStyle(e).getPropertyValue('pointer-events') === 'none')
    return none.filter((e) => !none.some((o) => o !== e && o.contains(e))).reverse()
  }

  #under(id: number): HTMLElement | null {
    const window = this.page.window as unknown as Window
    const at = id >= 0 ? this.point(id) : this.#windowPoint(window.innerWidth / 2, window.innerHeight / 2)
    if ('error' in at) return null
    const hit = this.dom.hitTest((at.x - this.offset()[0]) / this.host.zoom, (at.y - this.offset()[1]) / this.host.zoom)
    return hit < 0 ? null : this.#element(hit)
  }

  #windowPoint(x: number, y: number): PagePoint {
    return { x: Math.round(x * this.host.zoom + this.offset()[0]), y: Math.round(y * this.host.zoom + this.offset()[1]) }
  }

  static #token(given: unknown): string | null {
    return typeof given === 'string' && given !== '' ? given : null
  }

  static #chords(given: unknown): number[][] {
    const chords = Array.isArray(given) && given.every((chord) => Array.isArray(chord) && chord.every(Number.isInteger))
    if (!chords) throw new Error('keys: a list of chords of key codes')
    return given as number[][]
  }

  type(id: number, text: string, replace: boolean): { value: string | null } {
    const element = this.#element(id)
    if (!element) throw new Error(PageInspect.#gone(id))
    const target = this.#editable(element)
    if (!target) throw new Error('cannot type into this element')
    const window = this.page.window as unknown as typeof globalThis
    if (target instanceof window.HTMLInputElement || target instanceof window.HTMLTextAreaElement) {
      if (this.page.editing.disabledControl(target as never)) throw new Error('this field is disabled')
      if (this.page.editing.readOnlyControl(target as never)) throw new Error('this field is read-only')
    }
    if (target instanceof window.HTMLInputElement) {
      const kind = target.type.toLowerCase()
      if (PageInspect.SET_VALUE.has(kind)) {
        if (!replace) throw new Error(`an input of type "${kind}" takes no typed text; settext sets its value`)
        return { value: this.#setValue(target, text.trim()) }
      }
      if (!PageInspect.TYPE_INTO.has(kind)) throw new Error(`an input of type "${kind}" cannot be typed into`)
      if (kind === 'number' && replace && Number.isNaN(Number(text.trim()))) throw new Error('an input of type "number" takes a number')
    }
    const document = this.page.document as unknown as Document
    if (document.activeElement !== target) target.focus()
    if (replace) {
      if ('select' in target && typeof (target as Field).select === 'function') (target as Field).select()
      else {
        const selection = (this.page.window as unknown as Window).getSelection()
        selection?.selectAllChildren(target)
      }
      if (!text) this.page.editing.insertText(target as never, '', 'deleteContentBackward')
    }
    if (text) this.host.insertText(text)
    const value = 'value' in target ? String((target as Field).value) : (target.textContent ?? '')
    return { value: (target as Field).type === 'password' ? '•••' : value.slice(0, 200) }
  }

  #setValue(input: HTMLInputElement, value: string): string {
    const window = this.page.window as unknown as typeof globalThis
    const document = this.page.document as unknown as Document
    if (document.activeElement !== input) input.focus()
    Object.getOwnPropertyDescriptor(window.HTMLInputElement.prototype, 'value')!.set!.call(input, value)
    input.dispatchEvent(new window.Event('input', { bubbles: true, composed: true }))
    input.dispatchEvent(new window.Event('change', { bubbles: true }))
    return input.value
  }

  select(id: number, values: readonly string[]): { selected: string[] } {
    const element = this.#element(id)
    if (!element) throw new Error(PageInspect.#gone(id))
    const window = this.page.window as unknown as typeof globalThis
    const select = element instanceof window.HTMLSelectElement ? element : (element.closest('select') ?? element.querySelector('select'))
    if (!select) throw new Error('this element is not a <select> and has none inside')
    if (select.disabled) throw new Error('this <select> is disabled')
    const options = [...select.options]
    const picked = values.map((value) => {
      const option = options.find((o) => o.value === value) ?? options.find((o) => o.label === value || o.text === value)
      const listed = () => options.map((o) => JSON.stringify(o.value === o.text ? o.value : `${o.value} ${o.text}`)).join(', ')
      if (!option) throw new Error(`no option ${JSON.stringify(value)} (there are: ${listed()})`)
      const group = option.parentElement instanceof window.HTMLOptGroupElement && option.parentElement.disabled
      if (option.disabled || group) throw new Error(`option ${JSON.stringify(value)} is disabled`)
      return option
    })
    if (!select.multiple && picked.length > 1) throw new Error(`this <select> takes one option, got ${picked.length}`)
    if (select.multiple) for (const option of options) option.selected = picked.includes(option)
    else select.selectedIndex = picked[0]?.index ?? -1
    select.dispatchEvent(new window.Event('input', { bubbles: true, composed: true }))
    select.dispatchEvent(new window.Event('change', { bubbles: true }))
    return { selected: [...select.selectedOptions].map((o) => (o as HTMLOptionElement).value) }
  }

  focus(id: number): boolean {
    const element = this.#element(id)
    if (!element) throw new Error(PageInspect.#gone(id))
    element.focus()
    return (this.page.document as unknown as Document).activeElement === element
  }

  settle(quiet: number, max: number): Promise<number> {
    const window = this.page.window as unknown as typeof globalThis
    const document = this.page.document as unknown as Document
    const started = hostTime.now()
    let last = started
    const observer = new window.MutationObserver(() => (last = hostTime.now()))
    observer.observe(document, { subtree: true, childList: true, attributes: true, characterData: true })
    return new Promise((resolve) => {
      const check = () => {
        const now = hostTime.now()
        if (now - last >= quiet || now - started >= max) {
          observer.disconnect()
          return resolve(now - started)
        }
        hostTime.setTimeout(check, Math.min(quiet - (now - last), max - (now - started)))
      }
      hostTime.setTimeout(check, quiet)
    })
  }

  #element(id: number): HTMLElement | null {
    let node: Node | null
    try {
      node = this.page.nodeOf(id) as Node | null
    } catch {
      return null
    }
    while (node && node.nodeType !== 1) node = node.parentNode
    return node?.isConnected ? (node as HTMLElement) : null
  }

  static #gone(id: number): string {
    return `element ${id} is gone`
  }

  #rect(element: Element): DOMRect | null {
    const rect = element.getBoundingClientRect()
    return rect.width > 0 && rect.height > 0 ? rect : null
  }

  #hits(element: Element, rect: DOMRect): boolean {
    const hit = this.dom.hitTest(rect.left + rect.width / 2, rect.top + rect.height / 2)
    return hit >= 0 && this.#within(hit, element)
  }

  #within(hit: number, element: Element): boolean {
    const node = this.page.nodeOf(hit) as Node | null
    return !!node && (node === element || element.contains(node))
  }

  #describe(id: number): string {
    const node = this.page.nodeOf(id) as Element | null
    if (!node || node.nodeType !== 1) return `#${id}`
    const label = node.getAttribute('aria-label') ?? (node.textContent ?? '').trim().slice(0, 40)
    return `<${node.localName}${label ? ` "${label}"` : ''}> (${id})`
  }

  #editable(element: HTMLElement): HTMLElement | null {
    const document = this.page.document as unknown as Document
    for (let e: HTMLElement | null = element; e && e !== document.body; e = e.parentElement) {
      if (e instanceof (this.page.window as unknown as typeof globalThis).HTMLTextAreaElement) return e
      if (e instanceof (this.page.window as unknown as typeof globalThis).HTMLInputElement) return e
      if (e.isContentEditable) return e
    }
    const window = this.page.window as unknown as typeof globalThis
    const typable = (field: HTMLElement) =>
      !(field instanceof window.HTMLInputElement) || PageInspect.TYPE_INTO.has(field.type) || PageInspect.SET_VALUE.has(field.type)
    return [...element.querySelectorAll<HTMLElement>('input, textarea, [contenteditable]:not([contenteditable="false"])')].find(typable) ?? null
  }
}
