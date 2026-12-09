import { frameActivated, frameOf, type IframesNative, type WebInternals } from '@acde/dom'
import { keycodeOf } from '../keys'
import type { RawShellEvent } from '../native'
import { PageZoom } from '../zoom'

export interface FrameLookup {
  of(element: unknown): number | null
  activated(frame: number): void
}

const FRAMES: FrameLookup = { of: frameOf, activated: frameActivated }
const ESCAPE = keycodeOf('Escape')

export class FrameInput {
  readonly #page: WebInternals
  readonly #native: IframesNative
  #over: number | null = null
  #captured: number | null = null
  readonly #zoom: PageZoom
  readonly #frames: FrameLookup

  constructor(page: WebInternals, native: IframesNative, zoom = new PageZoom(), frames = FRAMES) {
    this.#page = page
    this.#native = native
    this.#zoom = zoom
    this.#frames = frames
  }

  static of(page: WebInternals, native: IframesNative | undefined, zoom?: PageZoom): FrameInput | null {
    return native ? new FrameInput(page, native, zoom) : null
  }

  take(raw: RawShellEvent): boolean {
    switch (raw.type) {
      case 'pointermove':
      case 'pointerdown':
      case 'pointerup':
      case 'wheel':
        return this.#pointer(this.#css(raw))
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
    const frame = this.#captured ?? this.#frames.of(element)
    this.#enter(frame)
    if (frame === null) return false
    if (raw.type === 'pointerdown') {
      this.#captured = frame
      this.#frames.activated(frame)
      ;(element as unknown as { focus(): void }).focus()
    }
    if (raw.type === 'pointerup') this.#captured = null
    this.#native.input(frame, raw)
    return true
  }

  #css(raw: RawShellEvent): RawShellEvent {
    if (this.#zoom.factor === 1) return raw
    const scaled: Record<string, number> = {}
    for (const key of ['x', 'y', 'deltaX', 'deltaY'] as const) if (raw[key] !== undefined) scaled[key] = this.#zoom.in(raw[key])
    return { ...raw, ...scaled }
  }

  #enter(frame: number | null): void {
    if (frame === this.#over) return
    if (this.#over === null) this.#page.input.leave()
    else this.#native.input(this.#over, { type: 'pointerleave' })
    this.#over = frame
  }

  #key(raw: RawShellEvent): boolean {
    const frame = this.#frames.of(this.#page.document.activeElement)
    if (frame === null) return false
    if (raw.type === 'keydown' && raw.code !== ESCAPE) this.#frames.activated(frame)
    this.#native.input(frame, raw)
    return true
  }
}
