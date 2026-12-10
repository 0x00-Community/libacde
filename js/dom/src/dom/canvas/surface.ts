import { dom, hasId, idOf } from '../realm'

export const canvasRealm = {
  parseColor: (text: string): ArrayLike<number> | null => dom.parseColor(text),
  limits: (): ArrayLike<number> => dom.canvasLimits(),
}

const versions = new WeakMap<object, number>()

export const canvasVersions = {
  bump(canvas: object): void {
    versions.set(canvas, (versions.get(canvas) ?? 0) + 1)
  },
  of(canvas: object): number {
    return versions.get(canvas) ?? 0
  },
}

export const canvasSources = {
  present(_canvas: CanvasElement): void {},
  resolve(image: unknown): unknown {
    return image
  },
}

export interface EncodedImage {
  readonly type: string
  readonly bytes: Uint8Array
}

export function exportQuality(quality: unknown): number {
  return typeof quality === 'number' ? quality : NaN
}

export interface CanvasNative {
  canvas(id: number, commands: Uint8Array): void
  measureText(id: number, font: string, text: string, letterSpacing: number, wordSpacing: number, spacingUnits: number): ArrayLike<number>
  toDataURL(id: number, type: string, quality: number): string
  getImageData(id: number, x: number, y: number, width: number, height: number): Uint8Array | null
  originClean(id: number): boolean
}

export interface Surface {
  readonly id: number
  readonly native: CanvasNative
}

export const SURFACE = Symbol('surface')

export interface CanvasElement {
  width: number
  height: number
  readonly [SURFACE]: Surface
}

export interface Drawable {
  readonly kind: 0 | 1
  readonly id: number
  readonly width: number
  readonly height: number
}

export function drawable(source: unknown): Drawable | null {
  const image = canvasSources.resolve(source) as { localName?: string, naturalWidth?: number, naturalHeight?: number, videoWidth?: number, videoHeight?: number } | null
  if (image && typeof image === 'object' && SURFACE in image) {
    const canvas = image as unknown as CanvasElement
    canvasSources.present(canvas)
    return { kind: 1, id: canvas[SURFACE].id, width: canvas.width, height: canvas.height }
  }
  if (image?.localName === 'video' && hasId(image)) return { kind: 1, id: idOf(image), width: image.videoWidth || NaN, height: image.videoHeight || NaN }
  if (image?.localName !== 'img' || !hasId(image)) return null
  return { kind: 0, id: idOf(image), width: image.naturalWidth || NaN, height: image.naturalHeight || NaN }
}
