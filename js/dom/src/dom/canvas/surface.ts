import { resolveUrl } from '../env'
import { dom, ID } from '../realm'
import { origins } from './origin'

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
  snapshot(image: unknown): unknown {
    return image
  },
}

export interface CanvasNative {
  canvas(id: number, commands: Uint8Array, attached?: ArrayBufferView): void
  measureText(id: number, font: string, text: string, letterSpacing: number, wordSpacing: number, spacingUnits: number): ArrayLike<number>
  toDataURL(id: number, type: string): string
  getImageData(id: number, x: number, y: number, width: number, height: number): Uint8Array | null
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
  readonly clean: boolean
}

function imageUrls(id: number): string[] {
  const src = dom.getAttribute(id, 'src')
  const set = (dom.getAttribute(id, 'srcset') ?? '').split(',').map((c) => c.trim().split(/\s+/)[0]!).filter(Boolean)
  return [src, ...set].filter((u): u is string => !!u).map(resolveUrl)
}

export function drawable(source: unknown): Drawable | null {
  const image = canvasSources.resolve(source) as { localName?: string, [ID]?: number, naturalWidth?: number, naturalHeight?: number } | null
  if (image && typeof image === 'object' && SURFACE in image) {
    const canvas = image as unknown as CanvasElement
    canvasSources.present(canvas)
    return { kind: 1, id: canvas[SURFACE].id, width: canvas.width, height: canvas.height, clean: origins.canvasClean(canvas) }
  }
  if (image?.localName === 'video') {
    const video = image as { videoWidth?: number; videoHeight?: number; readyState?: number; [ID]?: number }
    if (!video.videoWidth || !video.videoHeight || (video.readyState ?? 0) < 2) return null
    return { kind: 1, id: video[ID]!, width: video.videoWidth, height: video.videoHeight, clean: true }
  }
  if (image?.localName !== 'img') return null
  return { kind: 0, id: image[ID]!, width: image.naturalWidth || NaN, height: image.naturalHeight || NaN, clean: origins.imageClean(imageUrls(image[ID]!)) }
}

export function sourceClean(source: unknown): boolean {
  const image = drawable(source)
  return !image || image.clean
}
