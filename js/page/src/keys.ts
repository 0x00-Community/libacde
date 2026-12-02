import type { Modifiers, RawShellEvent, ShellEvent } from './native'

const KEYS: Record<number, readonly [string, string?]> = {
  1: ['Escape', 'Escape'], 12: ['Minus'], 13: ['Equal'], 14: ['Backspace', 'Backspace'], 15: ['Tab', 'Tab'],
  26: ['BracketLeft'], 27: ['BracketRight'], 28: ['Enter', 'Enter'], 29: ['ControlLeft', 'Control'], 39: ['Semicolon'],
  40: ['Quote'], 41: ['Backquote'], 42: ['ShiftLeft', 'Shift'], 43: ['Backslash'], 51: ['Comma'], 52: ['Period'],
  53: ['Slash'], 54: ['ShiftRight', 'Shift'], 55: ['NumpadMultiply', '*'], 56: ['AltLeft', 'Alt'], 57: ['Space'],
  58: ['CapsLock', 'CapsLock'], 87: ['F11', 'F11'], 88: ['F12', 'F12'], 96: ['NumpadEnter', 'Enter'],
  97: ['ControlRight', 'Control'], 100: ['AltRight', 'Alt'], 102: ['Home', 'Home'], 103: ['ArrowUp', 'ArrowUp'],
  104: ['PageUp', 'PageUp'], 105: ['ArrowLeft', 'ArrowLeft'], 106: ['ArrowRight', 'ArrowRight'], 107: ['End', 'End'],
  108: ['ArrowDown', 'ArrowDown'], 109: ['PageDown', 'PageDown'], 110: ['Insert', 'Insert'], 111: ['Delete', 'Delete'],
  99: ['PrintScreen', 'PrintScreen'], 125: ['MetaLeft', 'Meta'], 126: ['MetaRight', 'Meta'], 127: ['ContextMenu', 'ContextMenu'],
  71: ['Numpad7', '7'], 72: ['Numpad8', '8'], 73: ['Numpad9', '9'], 74: ['NumpadSubtract', '-'], 75: ['Numpad4', '4'], 76: ['Numpad5', '5'],
  77: ['Numpad6', '6'], 78: ['NumpadAdd', '+'], 79: ['Numpad1', '1'], 80: ['Numpad2', '2'], 81: ['Numpad3', '3'], 82: ['Numpad0', '0'],
  83: ['NumpadDecimal', '.'], 98: ['NumpadDivide', '/'],
}
for (const [row, start] of [['qwertyuiop', 16], ['asdfghjkl', 30], ['zxcvbnm', 44]] as const) {
  ;[...row].forEach((c, i) => (KEYS[start + i] = [`Key${c.toUpperCase()}`]))
}
;[...'1234567890'].forEach((c, i) => (KEYS[2 + i] = [`Digit${c}`]))
for (let i = 0; i < 10; i++) KEYS[59 + i] = [`F${i + 1}`, `F${i + 1}`]

const ALIASES: Record<string, number> = {
  ctrl: 29, control: 29, shift: 42, alt: 56, option: 56, super: 125, meta: 125, win: 125, cmd: 125, command: 125, enter: 28, return: 28, esc: 1, escape: 1, tab: 15, space: 57,
  backspace: 14, delete: 111, del: 111, up: 103, down: 108, left: 105, right: 106, home: 102, end: 107, pageup: 104, pagedown: 109,
  insert: 110, menu: 127, grave: 41, apostrophe: 40, page_up: 104, page_down: 109, prior: 104, next: 109, ' ': 57, '-': 12, '=': 13, '[': 26, ']': 27, ';': 39, "'": 40, '`': 41, '\\': 43, ',': 51, '.': 52, '/': 53,
}

const SHIFTED: Record<string, string> = {
  '!': '1', '@': '2', '#': '3', $: '4', '%': '5', '^': '6', '&': '7', '*': '8', '(': '9', ')': '0',
  _: '-', '+': '=', '{': '[', '}': ']', '|': '\\', ':': ';', '"': "'", '<': ',', '>': '.', '?': '/', '~': '`',
}
const NAMED: Record<string, string> = { plus: '+', multiply: '*', asterisk: '*', star: '*', minus: '-', divide: '/', period: '.', comma: ',' }

export function chordCodes(chord: string): number[] | null {
  const parts = chord === '+' ? ['+'] : chord.endsWith('++') ? [...chord.slice(0, -2).split('+'), '+'] : chord.split('+')
  if (parts.some((p) => !p)) return null
  const codes: number[] = []
  for (const part of parts) {
    const name = NAMED[part.toLowerCase()] ?? part
    const base = SHIFTED[name]
    const code = keyCode(base ?? name)
    if (code === null) return null
    if (base !== undefined || (parts.length === 1 && /^[A-Z]$/.test(name))) codes.push(keyCode('shift')!)
    codes.push(code)
  }
  return [...new Set(codes)]
}

const HELD: Readonly<Record<number, keyof Modifiers>> = { 29: 'ctrl', 97: 'ctrl', 42: 'shift', 54: 'shift', 56: 'alt', 100: 'alt', 125: 'meta', 126: 'meta' }

export function chordMatches(chord: string, keycode: number, modifiers: Modifiers | undefined, mac = false): boolean {
  const codes = chordCodes(chord.split('+').map((part) => (part.toLowerCase() === 'mod' ? (mac ? 'meta' : 'ctrl') : part)).join('+'))
  if (!codes) return false
  const held = { shift: false, ctrl: false, alt: false, meta: false }
  let main: number | null = null
  for (const code of codes) {
    const modifier = HELD[code]
    if (modifier) held[modifier] = true
    else main = code
  }
  if (main !== keycode) return false
  return (Object.keys(held) as (keyof Modifiers)[]).every((name) => held[name] === !!modifiers?.[name])
}

const CODES = new Map(Object.entries(KEYS).map(([code, [name]]) => [name, Number(code)]))

export function keycodeOf(code: string): number | null {
  return CODES.get(code) ?? null
}

export function keyCode(name: string): number | null {
  const lower = name.toLowerCase()
  if (lower in ALIASES) return ALIASES[lower]!
  for (const [code, [key]] of Object.entries(KEYS)) {
    const k = key.toLowerCase()
    if (k === lower || k === `key${lower}` || k === `digit${lower}`) return Number(code)
  }
  return null
}

const US_SHIFTED_DIGITS = ')!@#$%^&*('
const US_PUNCTUATION: Record<string, readonly [string, string]> = {
  Minus: ['-', '_'], Equal: ['=', '+'], BracketLeft: ['[', '{'], BracketRight: [']', '}'], Backslash: ['\\', '|'], Semicolon: [';', ':'],
  Quote: ["'", '"'], Backquote: ['`', '~'], Comma: [',', '<'], Period: ['.', '>'], Slash: ['/', '?'], Space: [' ', ' '],
}
const BUTTONS: Record<number, number> = { 272: 0, 273: 2, 274: 1, 275: 3, 276: 4 }
const MODIFIER: Record<string, keyof Modifiers> = { Shift: 'shift', Control: 'ctrl', Alt: 'alt', Meta: 'meta' }

export class ShellInput {
  readonly #hitTest: (x: number, y: number) => number | null
  readonly #mods = { shift: false, ctrl: false, alt: false, meta: false }
  readonly #held = new Map<number, { key: string; shift: boolean } | null>()
  #scale: number
  #zoom = 1

  constructor(hitTest: (x: number, y: number) => number | null, scale: number) {
    this.#hitTest = hitTest
    this.#scale = scale
  }

  track(raw: RawShellEvent): boolean {
    if (raw.type !== 'keydown' && raw.type !== 'keyup') return false
    const named = KEYS[raw.code ?? -1]?.[1]
    const mod = named ? MODIFIER[named] : undefined
    const down = raw.type === 'keydown'
    if (mod) this.#mods[mod] = down
    const repeat = down && this.#held.has(raw.code ?? 0)
    if (down && !repeat) this.#held.set(raw.code ?? 0, null)
    else if (!down) this.#held.delete(raw.code ?? 0)
    return repeat
  }

  release(): void {
    for (const name of Object.keys(this.#mods) as (keyof Modifiers)[]) this.#mods[name] = false
    this.#held.clear()
  }

  normalize(raw: RawShellEvent): ShellEvent | null {
    switch (raw.type) {
      case 'frame': return { type: 'frame', time: raw.time ?? performance.now() }
      case 'close': return { type: 'close' }
      case 'panelmove': {
        const [x, y, width, height] = [raw.x ?? 0, raw.y ?? 0, raw.width ?? 0, raw.height ?? 0].map((v) => this.#in(v)) as [number, number, number, number]
        return { type: 'panelmove', id: raw.code ?? 0, x, y, width, height }
      }
      case 'panelended': return { type: 'panelended', id: raw.code ?? 0, why: raw.key === 'parent-closed' ? 'parent-closed' : 'refused' }
      case 'panelclosed': return raw.key === 'dismissed' ? { type: 'panelended', id: raw.code ?? 0, why: 'dismissed' } : null
      case 'exit': return { type: 'exit' }
      case 'resize': return { type: 'resize', width: raw.width ?? 0, height: raw.height ?? 0, scale: raw.scale ?? this.#scale }
      case 'titlebararea': {
        const { x, y, width, height } = raw
        const shown = x !== undefined && y !== undefined && width !== undefined && height !== undefined
        return { type: 'titlebararea', area: shown ? [this.#in(x), this.#in(y), this.#in(width), this.#in(height)] : null }
      }
      case 'dndenter': {
        const [x, y] = [this.#in(raw.x ?? 0), this.#in(raw.y ?? 0)]
        return { type: 'dndenter', target: this.#hitTest(x, y), x, y, mime: raw.mime ?? [] }
      }
      case 'dndmove': {
        const [x, y] = [this.#in(raw.x ?? 0), this.#in(raw.y ?? 0)]
        return { type: 'dndmove', target: this.#hitTest(x, y), x, y }
      }
      case 'dnddrop': {
        const [x, y] = [this.#in(raw.x ?? 0), this.#in(raw.y ?? 0)]
        return { type: 'dnddrop', target: this.#hitTest(x, y), x, y, data: raw.data ?? {}, files: raw.files ?? [] }
      }
      case 'dndleave': return { type: 'dndleave' }
      case 'dragend': return { type: 'dragend', dropped: raw.button === 1 }
      case 'pointerleave': return { type: 'pointerleave', modifiers: { ...this.#mods } }
      case 'pointermove':
      case 'pointerdown':
      case 'pointerup':
      case 'wheel': {
        const x = this.#in(raw.x ?? 0), y = this.#in(raw.y ?? 0)
        const modifiers = { ...this.#mods }
        if (raw.type === 'wheel' && raw.scale !== undefined && raw.scale > 0) {
          return { type: 'wheel', target: this.#hitTest(x, y), x, y, deltaX: 0, deltaY: -100 * Math.log(raw.scale), modifiers: { ...modifiers, ctrl: true } }
        }
        if (raw.type === 'wheel') return { type: 'wheel', target: this.#hitTest(x, y), x, y, deltaX: this.#in(raw.deltaX ?? 0), deltaY: this.#in(raw.deltaY ?? 0), modifiers }
        const target = raw.type === 'pointermove' ? undefined : this.#hitTest(x, y)
        const movement = raw.type === 'pointermove' && raw.deltaX !== undefined ? ([this.#in(raw.deltaX), this.#in(raw.deltaY ?? 0)] as const) : undefined
        const button = BUTTONS[raw.button ?? 272] ?? 0
        return { type: raw.type, target, x, y, button: raw.pen?.eraser && button === 0 ? 5 : button, movement, modifiers, time: raw.stamp, pen: raw.pen }
      }
      case 'keydown':
      case 'keyup': {
        const [code, named] = KEYS[raw.code ?? -1] ?? [`Unidentified${raw.code}`]
        const pressed = raw.type === 'keyup' ? this.#held.get(raw.code ?? 0) : null
        const repeat = this.track(raw)
        const char = raw.key && raw.key >= ' ' && raw.key !== '\x7f' ? raw.key : null
        const shift = this.#mods.shift
        const typed = pressed && pressed.shift === shift ? pressed.key : null
        const key = named && named.length > 1 ? named : (char ?? typed ?? named ?? ShellInput.#fallback(code, shift))
        if (raw.type === 'keydown' && this.#held.has(raw.code ?? 0)) this.#held.set(raw.code ?? 0, { key, shift })
        return { type: raw.type, key, code, keycode: raw.code ?? 0, repeat, modifiers: { ...this.#mods } }
      }
      default: return null
    }
  }

  set scale(scale: number) {
    this.#scale = scale
  }

  set zoom(zoom: number) {
    this.#zoom = zoom
  }

  #in(value: number): number {
    return value / this.#zoom
  }

  static #fallback(code: string, shift: boolean): string {
    if (code.startsWith('Key')) return shift ? code.slice(3) : code.slice(3).toLowerCase()
    if (code.startsWith('Digit')) return shift ? US_SHIFTED_DIGITS[Number(code.slice(5))]! : code.slice(5)
    const us = US_PUNCTUATION[code]
    return us ? us[shift ? 1 : 0] : 'Unidentified'
  }
}
