import { now as clockNow, hostTime, isInstalled as clockInstalled } from '../core/clock'
import { eventCoalesced, eventTime, fireFromTask, listenedTypes, type Event } from '../core/event'
import { DOMException } from '../core/exception'
import { G, host } from '../core/host'
import { NONE, NodeType } from '../native'
import type { Element } from './element'
import { KeyboardEvent, MouseEvent, PointerEvent, WheelEvent } from './events'
import { focus, focusable, focusedElement, setFocus } from './focus'
import { activate } from './activation'
import { HTMLButtonElement, HTMLInputElement, submitImplicitly } from './forms'
import { pointerLockElement } from './pointerlock'
import { SelectInput } from './select'
import { PointerSelection } from './textselect'
import { RangeInput } from './rangeinput'
import { ScrollbarDrag } from './scrollbar'
import { CONNECTED, dom, documentId, ID, inner, moved, rootElementId, wrap } from './realm'
import { flags } from './element'
import { textField } from './editing'

export interface Modifiers {
  readonly shift?: boolean
  readonly ctrl?: boolean
  readonly alt?: boolean
  readonly meta?: boolean
}

export interface PenState {
  readonly pressure: number
  readonly tangentialPressure: number
  readonly tiltX: number
  readonly tiltY: number
  readonly twist: number
  readonly eraser: boolean
}

export interface PointerSample {
  readonly x: number
  readonly y: number
  readonly movement?: readonly [number, number]
  readonly time?: number
  readonly pen?: PenState
}

interface PointerOptions {
  readonly button?: number
  readonly modifiers?: Modifiers
  readonly target?: number | null
  readonly movement?: readonly [number, number]
  readonly time?: number
  readonly samples?: readonly PointerSample[]
  readonly pen?: PenState
}

interface KeyOptions {
  readonly modifiers?: Modifiers
  readonly repeat?: boolean
}

const HOVER_TYPES = [
  'pointermove', 'pointerover', 'pointerout', 'pointerenter', 'pointerleave', 'pointerrawupdate',
  'mousemove', 'mouseover', 'mouseout', 'mouseenter', 'mouseleave',
]
const FOCUSABLE = 'a[href],area[href],button,input,select,textarea,iframe,summary,[tabindex],[contenteditable]'
const DOUBLE_CLICK_MS = 500
const CLICK_SLOP = 5
const KEY_CODES: Record<string, number> = {
  Backspace: 8, Tab: 9, Enter: 13, Shift: 16, Control: 17, Alt: 18, Pause: 19, CapsLock: 20, Escape: 27, ' ': 32, PageUp: 33,
  PageDown: 34, End: 35, Home: 36, ArrowLeft: 37, ArrowUp: 38, ArrowRight: 39, ArrowDown: 40, Insert: 45, Delete: 46,
  Meta: 91, ContextMenu: 93, F1: 112, F2: 113, F3: 114, F4: 115, F5: 116, F6: 117, F7: 118, F8: 119, F9: 120, F10: 121,
  F11: 122, F12: 123, ';': 186, '=': 187, ',': 188, '-': 189, '.': 190, '/': 191, '`': 192, '[': 219, '\\': 220, ']': 221, "'": 222,
}

const CODE_KEY_CODES: Record<string, number> = {
  Minus: 189, Equal: 187, BracketLeft: 219, BracketRight: 221, Backslash: 220, IntlBackslash: 226, Semicolon: 186, Quote: 222, Backquote: 192,
  Comma: 188, Period: 190, Slash: 191, Space: 32, NumpadMultiply: 106, NumpadAdd: 107, NumpadSubtract: 109, NumpadDecimal: 110,
  NumpadDivide: 111, NumpadEnter: 13,
}
const SIDED = new Set(['Shift', 'Control', 'Alt', 'Meta'])

function keyCodeOf(key: string, code: string): number {
  if (/^[a-z]$/i.test(key)) return key.toUpperCase().charCodeAt(0)
  if (/^Key[A-Z]$/.test(code)) return code.charCodeAt(3)
  if (/^Digit[0-9]$/.test(code)) return code.charCodeAt(5)
  if (/^Numpad[0-9]$/.test(code)) return 96 + Number(code.slice(6))
  return CODE_KEY_CODES[code] ?? KEY_CODES[key] ?? (/^[0-9]$/.test(key) ? key.charCodeAt(0) : 0)
}

function locationOf(code: string): number {
  if (code.startsWith('Numpad')) return 3
  const side = /^(.+)(Left|Right)$/.exec(code)
  return side && SIDED.has(side[1]!) ? (side[2] === 'Left' ? 1 : 2) : 0
}

function buttonBit(button: number): number {
  return 1 << (button === 1 ? 2 : button === 2 ? 1 : button)
}

function mods(modifiers: Modifiers | undefined) {
  return { shiftKey: !!modifiers?.shift, ctrlKey: !!modifiers?.ctrl, altKey: !!modifiers?.alt, metaKey: !!modifiers?.meta }
}

export class Input {
  #hover: Element | null = null
  #path: Element[] = []
  #pressed: Element | null = null
  #spacePress: number | null = null
  #buttons = 0
  #lastDown = { at: 0, x: 0, y: 0, count: 0 }
  #noCompat = false
  #last = { x: 0, y: 0 }
  #time: number | undefined
  #shift = 0
  #pen: PenState | undefined
  #hoverInit: Record<string, unknown> | null = null
  #untracked = false
  capture: Element | null = null
  readonly selects = new SelectInput()
  readonly text = new PointerSelection()
  readonly ranges = new RangeInput()
  readonly scrollbars = new ScrollbarDrag()
  onKeyDefault: (target: Element, key: string, code: string, modifiers: Modifiers) => void = () => {}

  elementAt(target: number | null | undefined, x: number, y: number, ignoreCapture = false): Element {
    const locked = pointerLockElement()
    if (locked) return locked
    if (!ignoreCapture && this.capture?.[CONNECTED]) return this.capture
    let id = target === undefined ? dom.hitTest(x, y) : (target ?? NONE)
    if (id !== NONE && dom.nodeType(id) === NodeType.Text) id = dom.parent(id)
    const element = id === NONE || dom.nodeType(id) !== NodeType.Element ? null : wrap<Element>(id)
    return element?.[CONNECTED] ? element : (wrap<Element>(rootElementId()) ?? (wrap<Element>(documentId) as Element))
  }

  #fire(target: Element, type: string, init: Record<string, unknown>, Kind: new (type: string, init: Record<string, unknown>) => Event = MouseEvent as never): boolean {
    const event = new Kind(type, { bubbles: true, cancelable: true, composed: true, view: G, ...init })
    if (this.#time !== undefined) eventTime(event, this.#time)
    return fireFromTask(target, event)
  }

  #coalesced(target: Element, x: number, y: number, options: PointerOptions): PointerEvent[] {
    const samples = options.samples?.length ? options.samples : [{ x, y, movement: options.movement, time: options.time, pen: options.pen }]
    let { x: px, y: py } = this.#last
    return samples.map((sample) => {
      const movement = sample.movement ?? [sample.x - px, sample.y - py]
      px = sample.x
      py = sample.y
      const event = new PointerEvent('pointermove', { view: G, ...this.#init(sample.x, sample.y, { ...options, movement, pen: sample.pen }) })
      eventCoalesced(event, target)
      const time = sample.time === undefined ? this.#time : sample.time + this.#shift
      if (time !== undefined) eventTime(event, time)
      return event
    })
  }


  #init(x: number, y: number, options: PointerOptions, button = 0) {
    const [movementX, movementY] = options.movement ?? [x - this.#last.x, y - this.#last.y]
    const init = { clientX: x, clientY: y, screenX: x, screenY: y, movementX, movementY, button, buttons: this.#buttons, isPrimary: true, width: 1, height: 1, ...mods(options.modifiers) }
    const pen = options.pen
    if (!pen) return { ...init, pointerId: 1, pointerType: 'mouse', pressure: this.#buttons ? 0.5 : 0 }
    const { pressure, tangentialPressure, tiltX, tiltY, twist } = pen
    return { ...init, pointerId: 2, pointerType: 'pen', pressure, tangentialPressure, tiltX, tiltY, twist }
  }

  #pointer(target: Element, type: string, init: Record<string, unknown>, detail = 0, pointerOnly: Record<string, unknown> = {}): boolean {
    const pointer = this.#fire(target, `pointer${type}`, { ...init, ...pointerOnly }, PointerEvent as never)
    if (type === 'down') this.#noCompat = !pointer
    const mouse = this.#noCompat && (type === 'down' || type === 'up' || type === 'move') ? true : this.#fire(target, `mouse${type}`, { ...init, detail })
    if (type === 'up') this.#noCompat = false
    return mouse
  }

  #chain(node: Element | null): number[] {
    if (!node) return []
    const list = [node[ID]]
    const up = dom.ancestors(node[ID])
    for (let i = 0; i < up.length && up[i] !== documentId; i++) list.push(up[i]!)
    return list
  }

  #boundary(id: number, type: string, init: Record<string, unknown>, related: Element | null): void {
    this.#fire(wrap<Element>(id)!, type, { ...init, bubbles: false, cancelable: false, relatedTarget: related }, (type.startsWith('pointer') ? PointerEvent : MouseEvent) as never)
  }

  #hoverTo(target: Element | null, init: Record<string, unknown>): void {
    if (pointerLockElement()) return
    const previous = this.#hoverInit
    this.#hoverInit = init
    if (previous && this.#hover && previous.pointerId !== init.pointerId) return this.#switchPointer(target, previous, init)
    if (this.#hover === target && (!target || inner(target, 'isConnected'))) return
    const old = this.#hover?.[CONNECTED] ? this.#hover : (this.#path.find((e) => inner(e, 'isConnected')) ?? null)
    const was = this.#chain(old), now = this.#chain(target)
    this.#hover = target
    this.#path = now.map((id) => wrap<Element>(id)!)
    if (old === target) return
    const wasSet = new Set(was), nowSet = new Set(now)
    if (old) {
      this.#pointer(old, 'out', { ...init, relatedTarget: target })
      for (const id of was) if (!nowSet.has(id)) for (const type of ['pointerleave', 'mouseleave']) this.#boundary(id, type, init, target)
    }
    if (!target) return
    this.#pointer(target, 'over', { ...init, relatedTarget: old })
    for (let i = now.length - 1; i >= 0; i--) if (!wasSet.has(now[i]!)) for (const type of ['pointerenter', 'mouseenter']) this.#boundary(now[i]!, type, init, old)
  }

  #switchPointer(target: Element | null, was: Record<string, unknown>, init: Record<string, unknown>): void {
    const old = this.#hover?.[CONNECTED] ? this.#hover : (this.#path.find((e) => inner(e, 'isConnected')) ?? null)
    const before = this.#chain(old), after = this.#chain(target)
    this.#hover = target
    this.#path = after.map((id) => wrap<Element>(id)!)
    const beforeSet = new Set(before), afterSet = new Set(after)
    const moved = old !== target
    if (old) {
      this.#fire(old, 'pointerout', { ...was, relatedTarget: null }, PointerEvent as never)
      for (const id of before) this.#boundary(id, 'pointerleave', was, null)
      if (moved) {
        this.#fire(old, 'mouseout', { ...init, relatedTarget: target })
        for (const id of before) if (!afterSet.has(id)) this.#boundary(id, 'mouseleave', init, target)
      }
    }
    if (!target) return
    this.#fire(target, 'pointerover', { ...init, relatedTarget: null }, PointerEvent as never)
    for (let i = after.length - 1; i >= 0; i--) this.#boundary(after[i]!, 'pointerenter', init, null)
    if (!moved) return
    this.#fire(target, 'mouseover', { ...init, relatedTarget: old })
    for (let i = after.length - 1; i >= 0; i--) if (!beforeSet.has(after[i]!)) this.#boundary(after[i]!, 'mouseenter', init, old)
  }

  leave(options: PointerOptions = {}): void {
    if (this.capture) return
    if (this.#untracked && !this.#watched()) return
    this.#resync()
    this.#hoverTo(null, this.#init(this.#last.x, this.#last.y, { pen: this.#pen, ...options }))
  }

  pointer(type: 'pointermove' | 'pointerdown' | 'pointerup', x: number, y: number, options: PointerOptions = {}): void {
    focus.modality = 'pointer'
    this.#pen = options.pen
    moved()
    if (this.scrollbars.pointer(type, x, y, options.button ?? 0) || this.selects.pointer(type, x, y)) {
      if (type === 'pointerup') this.#release(options.button ?? 0)
      this.#last = { x, y }
      return
    }
    this.#shift = clockInstalled() ? clockNow() - hostTime.now() : 0
    this.#time = options.time === undefined ? undefined : options.time + this.#shift
    try {
      if (type === 'pointermove') this.#move(x, y, options)
      else if (type === 'pointerdown') this.#down(x, y, options)
      else this.#up(x, y, options)
    } finally {
      this.#time = undefined
    }
    this.#last = { x, y }
  }

  #resync(): void {
    if (!this.#untracked) return
    this.#untracked = false
    const was = this.elementAt(undefined, this.#last.x, this.#last.y, true)
    this.#hover = was
    this.#hoverInit = null
    this.#path = this.#chain(was).map((id) => wrap<Element>(id)!)
  }

  movesWanted(): boolean {
    return this.#watched() || this.selects.picker !== null
  }

  #watched(): boolean {
    if (this.#buttons || this.capture || pointerLockElement() || flags.inlineHandlers) return true
    for (const type of HOVER_TYPES) if (listenedTypes.has(type)) return true
    return false
  }

  #move(x: number, y: number, options: PointerOptions): void {
    if (!this.#watched()) {
      this.#untracked = true
      return
    }
    this.#resync()
    const target = this.elementAt(options.target, x, y)
    const init = this.#init(x, y, options)
    this.#hoverTo(this.capture ? this.elementAt(options.target, x, y, true) : target, init)
    if (this.#pointer(target, 'move', init, 0, { coalescedEvents: this.#coalesced(target, x, y, options) }) && this.#buttons & 1) {
      if (this.text.dragging) this.text.move(x, y)
      if (this.ranges.dragging) this.ranges.move(x)
    }
  }

  #down(x: number, y: number, options: PointerOptions): void {
    const target = this.elementAt(options.target, x, y)
    const button = options.button ?? 0
    this.#buttons |= buttonBit(button)
    const init = this.#init(x, y, options, button)
    this.#resync()
    this.#hoverTo(target, init)
    activate()
    this.#pressed = target
    dom.setActive(target[ID])
    const now = host.now(), last = this.#lastDown
    const count = button === 0 && now - last.at < DOUBLE_CLICK_MS && Math.hypot(x - last.x, y - last.y) < CLICK_SLOP ? last.count + 1 : 1
    if (button === 0) this.#lastDown = { at: now, x, y, count }
    if (this.#pointer(target, 'down', init, count)) {
      let candidate: Element | null = inner(target, 'closest').call(target, FOCUSABLE)
      while (candidate && !focusable(candidate[ID])) {
        const parent: Element | null = inner(candidate, 'parentElement')
        candidate = parent && inner(parent, 'closest').call(parent, FOCUSABLE)
      }
      if (candidate) setFocus(candidate)
      else if (focusedElement()) setFocus(null)
      if (button === 0) {
        this.selects.pressed(target, x, y, options.modifiers ?? {})
        this.text.down(target, x, y, count, options.modifiers ?? {})
        this.ranges.down(target, x)
      }
    }
    if (button === 2) this.#fire(target, 'contextmenu', init)
  }

  #up(x: number, y: number, options: PointerOptions): void {
    const target = this.elementAt(options.target, x, y)
    const button = options.button ?? 0
    this.#buttons &= ~buttonBit(button)
    if (button === 0) {
      this.text.up()
      this.ranges.up()
    }
    const init = this.#init(x, y, options, button)
    this.#pointer(target, 'up', init, button === 0 ? this.#lastDown.count : 1)
    dom.setActive(NONE)
    if (this.capture) {
      const captured = this.capture
      this.capture = null
      this.#fire(captured, 'lostpointercapture', { ...init, bubbles: false, cancelable: false }, PointerEvent as never)
    }
    const pressed = this.#pressed
    this.#pressed = null
    if (!pressed) return
    let common: Element | null = pressed
    while (common && !inner(common, 'contains').call(common, target)) common = inner(common, 'parentElement')
    if (!common) return
    if (button !== 0) {
      if (button === 1) this.#fire(common, 'auxclick', { ...init, detail: 1 }, PointerEvent as never)
      return
    }
    const count = this.#lastDown.count
    this.#fire(common, 'click', { ...init, detail: count }, PointerEvent as never)
    if (count === 2) this.#fire(common, 'dblclick', { ...init, detail: 2 })
  }

  #release(button: number): void {
    this.#buttons &= ~buttonBit(button)
    if (button === 0) {
      this.text.up()
      this.ranges.up()
    }
    this.#pressed = null
    dom.setActive(NONE)
  }

  wheel(x: number, y: number, deltaX: number, deltaY: number, options: PointerOptions = {}): boolean {
    if (this.selects.wheel(x, y)) return false
    const target = this.elementAt(options.target, x, y)
    return this.#fire(target, 'wheel', { ...this.#init(x, y, options), deltaX, deltaY }, WheelEvent as never)
  }

  key(type: 'keydown' | 'keyup', key: string, code: string, options: KeyOptions = {}): boolean {
    focus.modality = 'keyboard'
    if (this.selects.picker && (type === 'keyup' || this.selects.key(key, options.modifiers ?? {}))) return false
    const target = focusedElement() ?? wrap<{ body: Element | null }>(documentId)!.body ?? this.elementAt(null, 0, 0)
    const spacePress = this.#spacePress
    if (key === ' ' && (type === 'keyup' || !options.repeat)) this.#spacePress = null
    const keyCode = keyCodeOf(key, code)
    if (type === 'keydown' && key !== 'Escape') activate()
    const init = { key, code, keyCode, which: keyCode, location: locationOf(code), repeat: !!options.repeat, ...mods(options.modifiers) }
    if (!this.#fire(target, type, init, KeyboardEvent as never)) return false
    if (type === 'keyup') {
      if (key === ' ' && spacePress === focus.revision && this.#keyboardButton(target, key)) {
        this.#keyboardClick(target, options.modifiers)
      }
      return true
    }
    if (key === 'Tab' && !options.modifiers?.ctrl && !options.modifiers?.alt && !options.modifiers?.meta) {
      this.tab(!!options.modifiers?.shift)
      return true
    }
    const ctrl = !!(options.modifiers?.ctrl || options.modifiers?.meta)
    if ((key.length === 1 || key === 'Enter') && !ctrl) {
      const char = key === 'Enter' ? 13 : key.charCodeAt(0)
      if (!this.#fire(target, 'keypress', { ...init, keyCode: char, charCode: char, which: char }, KeyboardEvent as never)) return false
    }
    if (this.selects.keyDefault(target, key, options.modifiers ?? {})) return true
    if (!ctrl && !options.modifiers?.alt && this.ranges.key(target, key)) return true
    if (key === 'Enter' && this.#keyboardButton(target, key)) {
      this.#keyboardClick(target, options.modifiers)
      return true
    }
    if (key === ' ' && !options.repeat && this.#keyboardButton(target, key)) {
      this.#spacePress = focus.revision
      return true
    }
    if (key === 'Enter' && !ctrl && target instanceof HTMLInputElement && !textField(target)) {
      submitImplicitly(target)
      return true
    }
    this.onKeyDefault(target, key, code, options.modifiers ?? {})
    return true
  }

  #keyboardButton(target: Element, key: string): boolean {
    const type = target instanceof HTMLInputElement ? target.type : null
    const button = target instanceof HTMLButtonElement || type === 'submit' || type === 'reset' || type === 'button' || type === 'image'
    const toggle = key === ' ' && (type === 'checkbox' || type === 'radio')
    return (button || toggle) && focus.windowActive && focus.id === target[ID] && focusable(target[ID])
  }

  #keyboardClick(target: Element, modifiers: Modifiers | undefined): void {
    this.#fire(target, 'click', { pointerId: -1, ...mods(modifiers) }, PointerEvent as never)
  }

  tab(back: boolean): void {
    const candidates = [...dom.querySelectorAll(documentId, FOCUSABLE)].filter((id) => {
      const index = dom.getAttribute(id, 'tabindex')
      return (index === null || parseInt(index, 10) >= 0) && focusable(id)
    })
    if (candidates.length === 0) return
    const order = candidates.map((id, i) => ({ id, i, t: parseInt(dom.getAttribute(id, 'tabindex') ?? '0', 10) || 0 })).sort((a, b) => (a.t > 0 && b.t > 0 ? a.t - b.t || a.i - b.i : a.t > 0 ? -1 : b.t > 0 ? 1 : a.i - b.i)).map((e) => e.id)
    const at = order.indexOf(focus.id)
    const next = order[(at + (back ? -1 : 1) + order.length + (at === -1 && back ? 1 : 0)) % order.length]!
    setFocus(wrap<Element>(next), true)
  }

  setPointerCapture(element: Element, pointerId: number): void {
    if (!inner(element, 'isConnected')) throw new DOMException("Failed to execute 'setPointerCapture' on 'Element': The element is not connected.", 'InvalidStateError')
    if (this.capture === element) return
    this.capture = element
    this.#fire(element, 'gotpointercapture', { pointerId, bubbles: false, cancelable: false }, PointerEvent as never)
  }

  releasePointerCapture(element: Element, pointerId: number): void {
    if (this.capture !== element) return
    this.capture = null
    this.#fire(element, 'lostpointercapture', { pointerId, bubbles: false, cancelable: false }, PointerEvent as never)
  }
}
