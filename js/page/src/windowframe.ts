import type { AppFrame } from '@acde/api'
import type { FrameChoice } from './contract'
import { FrameThemes } from './frametheme.ts'
import type { NativeSurface } from './native'

export type FrameArgs = [kind: number, height: number, shown: number, color: number, symbol: number, x: number, y: number, area: boolean]

export class WindowFrames {
  static readonly MIN_HEIGHT = 16
  static readonly MAX_HEIGHT = 128
  static readonly #SHOWN: readonly FrameChoice['shown'][] = ['always', 'hover', 'never']
  static readonly #KEYS = ['height', 'color', 'symbolColor', 'visible', 'position', 'titlebarArea']

  readonly #surface: Pick<NativeSurface, 'setFrame'>
  readonly #titlebar: number
  readonly #changed: (choice: FrameChoice, offset: readonly [number, number]) => void
  #choice: FrameChoice

  constructor(
    surface: Pick<NativeSurface, 'setFrame'>,
    titlebar: number,
    current: FrameChoice,
    changed: (choice: FrameChoice, offset: readonly [number, number]) => void,
  ) {
    this.#surface = surface
    this.#titlebar = titlebar
    this.#choice = current
    this.#changed = changed
  }

  static of(frame: AppFrame | undefined): FrameChoice {
    return { frame: frame ?? true, height: null, shown: 'always', color: null, symbol: null, position: null, area: true }
  }

  static offset(choice: FrameChoice, titlebar: number): number {
    return choice.frame === true ? titlebar : 0
  }

  static kept(wire: unknown): FrameChoice | null {
    if (typeof wire !== 'object' || wire === null) return null
    const { frame, height, shown, color, symbol, position, area } = wire as Record<string, unknown>
    const visible = shown === 'hover' ? 'hover' : shown === 'never' ? false : true
    const place = Array.isArray(position) && position.length === 2 ? { x: position[0], y: position[1] } : null
    const colorOf = (value: unknown) => (typeof value === 'number' && value >= 0 ? `#${value.toString(16).padStart(8, '0')}` : null)
    const parsed = WindowFrames.parse(frame, { height, color: colorOf(color), symbolColor: colorOf(symbol), visible, position: place, titlebarArea: area !== false })
    return typeof parsed === 'string' ? null : parsed
  }

  get frame(): AppFrame {
    return this.#choice.frame
  }

  static parse(frame: unknown, controls: unknown): FrameChoice | string {
    if (frame !== true && frame !== false && frame !== 'overlay') return `frame is true, false or 'overlay', not ${JSON.stringify(frame)}`
    if (controls === undefined || controls === null) return WindowFrames.of(frame)
    if (typeof controls !== 'object' || Array.isArray(controls)) return 'controls is an object'
    const given = controls as Record<string, unknown>
    const unknown = Object.keys(given).filter((key) => !WindowFrames.#KEYS.includes(key))
    if (unknown.length) return `controls has no ${unknown.join(', ')} (${WindowFrames.#KEYS.join(', ')})`
    const height = given['height']
    if (height !== undefined && height !== null && (typeof height !== 'number' || !(height >= WindowFrames.MIN_HEIGHT && height <= WindowFrames.MAX_HEIGHT))) {
      return `controls.height is a number from ${WindowFrames.MIN_HEIGHT} to ${WindowFrames.MAX_HEIGHT}`
    }
    const color = (key: string): number | null | string => {
      const value = given[key]
      if (value === undefined || value === null) return null
      return FrameThemes.color(value) ?? `controls.${key} is not a color (#rgb, #rgba, #rrggbb, #rrggbbaa, rgb() or rgba()): ${JSON.stringify(value)}`
    }
    const [background, symbol] = [color('color'), color('symbolColor')]
    if (typeof background === 'string') return background
    if (typeof symbol === 'string') return symbol
    const visible = given['visible']
    if (visible !== undefined && visible !== true && visible !== false && visible !== 'hover') return `controls.visible is true, false or 'hover'`
    const place = given['position']
    let position: readonly [number, number] | null = null
    if (place !== undefined && place !== null) {
      const { x, y } = place as { x?: unknown; y?: unknown }
      if (typeof place !== 'object' || typeof x !== 'number' || typeof y !== 'number' || !Number.isFinite(x) || !Number.isFinite(y)) {
        return 'controls.position is {x, y} (finite numbers) or null'
      }
      position = [x, y]
    }
    const area = given['titlebarArea']
    if (area !== undefined && typeof area !== 'boolean') return 'controls.titlebarArea is a boolean'
    return {
      frame,
      height: typeof height === 'number' ? Math.round(height) : null,
      shown: visible === 'hover' ? 'hover' : visible === false ? 'never' : 'always',
      color: background,
      symbol,
      position,
      area: area !== false,
    }
  }

  static args(choice: FrameChoice, titlebar: number): FrameArgs {
    const kind = choice.frame === false ? 0 : choice.frame === 'overlay' ? 2 : 1
    const height = choice.frame === 'overlay' ? (choice.height ?? titlebar) : titlebar
    const [x, y] = choice.position ?? [NaN, NaN]
    return [kind, height, WindowFrames.#SHOWN.indexOf(choice.shown), choice.color ?? -1, choice.symbol ?? -1, x, y, choice.area]
  }

  set(frame: unknown, controls?: unknown): void {
    const choice = WindowFrames.parse(frame, controls)
    if (typeof choice === 'string') throw new TypeError(`acde.window.setFrame: ${choice}`)
    if (typeof this.#surface.setFrame !== 'function') {
      throw Object.assign(new Error('acde.window.setFrame: this window system cannot do it (see acde:capabilities window)'), { name: 'NotSupportedError' })
    }
    const offset = this.#surface.setFrame(...WindowFrames.args(choice, this.#titlebar))
    this.#choice = choice
    this.#changed(choice, offset)
  }
}
