import type { TextInputState } from './text'
import { Level, Log } from './log'
import { callOn } from './primordials'

export interface NativeIme {
  readonly backend: 'text-input' | 'host'
  show(state: TextInputState): void
  hide(): void
}

export type TextInputArgs =
  | []
  | [text: string, cursor: number, anchor: number, purpose: number, hints: number, x: number, y: number, width: number, height: number]

export interface TextInputShell {
  readonly textInput?: boolean
  setTextInput?(...args: TextInputArgs): void
  setImeArea?(x: number, y: number, width: number, height: number): void
}

export class InputMethod {
  readonly #native: NativeIme
  #shown: TextInputState | null = null

  constructor(native: NativeIme) {
    this.#native = native
  }

  static of(shell: TextInputShell): InputMethod | null {
    if (shell.textInput && shell.setTextInput) {
      const set = shell.setTextInput
      return new InputMethod({
        backend: 'text-input',
        show: ({ secret, text, cursor, anchor, purpose, hints, rect }) =>
          callOn(shell, set, secret ? '' : text, secret ? 0 : cursor, secret ? 0 : anchor, purpose, hints, rect.x, rect.y, rect.width, rect.height),
        hide: () => callOn(shell, set),
      })
    }
    if (!shell.setImeArea) return null
    const place = shell.setImeArea
    return new InputMethod({ backend: 'host', show: ({ rect }) => callOn(shell, place, rect.x, rect.y, rect.width, rect.height), hide: () => undefined })
  }

  focus(state: TextInputState): void {
    const shown = this.#shown
    if (shown && InputMethod.#same(shown, state)) return
    if (!shown) InputMethod.#note(`input method: a text field takes it (${this.#native.backend})`)
    this.#shown = state
    this.#native.show(state)
  }

  blur(): void {
    if (!this.#shown) return
    InputMethod.#note('input method: no text field holds it')
    this.#shown = null
    this.#native.hide()
  }

  close(): void {
    this.blur()
  }

  static #same(a: TextInputState, b: TextInputState): boolean {
    const [r, s] = [a.rect, b.rect]
    return a.text === b.text && a.cursor === b.cursor && a.anchor === b.anchor && a.secret === b.secret && a.purpose === b.purpose
      && a.hints === b.hints && r.x === s.x && r.y === s.y && r.width === s.width && r.height === s.height
  }

  static #note(line: string): void {
    try {
      if (Log.enabled('acde_host', Level.Info)) Log.write(Level.Info, 'acde_host', line)
    } catch {
      return
    }
  }
}
