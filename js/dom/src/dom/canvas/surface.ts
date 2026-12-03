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
  /**
   * Whether it has pixels to give (HTML's image usability): an `<img>` with no `src` or still loading has none yet
   * ('pending': drawing it draws nothing, silently), one whose fetch or decoding failed is 'broken'. A canvas, video or
   * bitmap that resolved here always has.
   */
  readonly usable: 'yes' | 'pending' | 'broken'
}

const enum ImageState {
  Loading = 0,
  Loaded = 1,
}


export function drawable(source: unknown): Drawable | null {
  const image = canvasSources.resolve(source) as { localName?: string, [ID]?: number, naturalWidth?: number, naturalHeight?: number } | null
  if (image && typeof image === 'object' && SURFACE in image) {
    const canvas = image as unknown as CanvasElement
    canvasSources.present(canvas)
    const placeholder = origins.placeholderOf(canvas)
    const clean = placeholder === undefined ? origins.canvasClean(canvas) : dom.placeholderClean(placeholder)
    return { kind: 1, id: canvas[SURFACE].id, width: canvas.width, height: canvas.height, clean, usable: 'yes' }
  }
  if (image?.localName === 'video') {
    const video = image as { videoWidth?: number; videoHeight?: number; readyState?: number; [ID]?: number }
    if (!video.videoWidth || !video.videoHeight || (video.readyState ?? 0) < 2) return null
    return { kind: 1, id: video[ID]!, width: video.videoWidth, height: video.videoHeight, clean: origins.mediaClean(image), usable: 'yes' }
  }
  if (image?.localName !== 'img') return null
  const id = image[ID]!
  // the native state and the origin-clean flag are read together from the image the node holds now; the native side
  // draws an <img> recorded as clean only while its image still is (see the render's `Env::source`)
  const state = dom.getAttribute(id, 'src') ? dom.imageState(id)[2] : ImageState.Loading
  const usable = state === ImageState.Loaded ? 'yes' : state === ImageState.Loading ? 'pending' : 'broken'
  return { kind: 0, id, width: image.naturalWidth || NaN, height: image.naturalHeight || NaN, clean: usable !== 'yes' || dom.imageOriginClean(id), usable }
}

/** Whether no pixel that is not origin-clean can come from `source` (one with no pixels gives none) */
export function sourceClean(source: unknown): boolean {
  const image = drawable(source)
  return !image || image.clean
}
