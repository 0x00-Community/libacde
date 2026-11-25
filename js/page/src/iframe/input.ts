import { frameOf, type IframesNative, type WebInternals } from '@acde/dom'
import type { RawShellEvent } from '../native'

export class FrameInput {
  readonly #page: WebInternals
  readonly #native: IframesNative
  #over: number | null = null
  #captured: number | null = null

  constructor(page: WebInternals, native: IframesNative) {
    this.#page = page
    this.#native = native
  }

  static of(page: WebInternals, native: IframesNative | undefined): FrameInput | null {
    return native ? new FrameInput(page, native) : null
  }

  take(raw: RawShellEvent): boolean {
    switch (raw.type) {
      case 'pointermove':
      case 'pointerdown':
      case 'pointerup':
      case 'wheel':
        return this.#pointer(raw)
      case 'pointerleave':
        this.#enter(null)
        return false
      case 'keydown':
      case 'keyup':
        return this.#key(raw)
      default:
        return false
    }
  }

  #pointer(raw: RawShellEvent): boolean {
    const element = this.#page.input.elementAt(undefined, raw.x ?? 0, raw.y ?? 0, true)
    const frame = this.#captured ?? frameOf(element)
    this.#enter(frame)
    if (frame === null) return false
    if (raw.type === 'pointerdown') {
      this.#captured = frame
      ;(element as unknown as { focus(): void }).focus()
    }
    if (raw.type === 'pointerup') this.#captured = null
    this.#native.input(frame, raw)
    return true
  }

  #enter(frame: number | null): void {
    if (frame === this.#over) return
    if (this.#over === null) this.#page.input.leave()
    else this.#native.input(this.#over, { type: 'pointerleave' })
    this.#over = frame
  }

  #key(raw: RawShellEvent): boolean {
    const frame = frameOf(this.#page.document.activeElement)
    if (frame === null) return false
    this.#native.input(frame, raw)
    return true
  }
}
