import type { NativeSurface } from './native'
import { bare, callOn } from './primordials'

export class PageZoom {
  static readonly MIN = 0.25
  static readonly MAX = 5
  factor = 1

  static clamp(factor: number): number {
    if (typeof factor !== 'number' || !Number.isFinite(factor) || factor <= 0) throw new RangeError('acde.window.setZoom: the zoom is a positive number (1 is 100%)')
    return Math.min(PageZoom.MAX, Math.max(PageZoom.MIN, factor))
  }

  out(value: number): number {
    return value * this.factor
  }

  in(value: number): number {
    return value / this.factor
  }
}

export function zoomedSurface(surface: NativeSurface, zoom: PageZoom): NativeSurface {
  const z = (value: number) => zoom.out(value)
  const { setImeArea, setTextInput } = surface
  return bare({
    ...surface,
    ...(setImeArea && { setImeArea: (x: number, y: number, width: number, height: number) => callOn(surface, setImeArea, z(x), z(y), z(width), z(height)) }),
    ...(setTextInput && {
      setTextInput: (...args: Parameters<NonNullable<NativeSurface['setTextInput']>>) => {
        if (args.length === 0) return callOn(surface, setTextInput)
        const [text, cursor, anchor, purpose, hints, x, y, width, height] = args
        return callOn(surface, setTextInput, text, cursor, anchor, purpose, hints, z(x), z(y), z(width), z(height))
      },
    }),
    setGrabHint: (x, y, width, height, edges) => surface.setGrabHint(z(x), z(y), z(width), z(height), edges),
    setBackdrop: (x, y, width, height, radius, blur, saturate, brightness, k) =>
      surface.setBackdrop(z(x), z(y), z(width), z(height), z(radius), z(blur), saturate, brightness, k),
  })
}
