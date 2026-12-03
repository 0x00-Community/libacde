import { Blob } from '../core/blob'
import { serializable } from '../core/clone'
import { unbase64 } from '../core/encoding'
import { defineHandlers, EventTarget } from '../core/event'
import { DOMException } from '../core/exception'
import { tag } from '../core/host'
import { ImageData } from '../core/imagedata'
import { inTransfer, transferable } from '../core/message'
import { canvases, canvasSources, OffscreenContext2d, SURFACE, type CanvasNative, type Surface } from './canvas'
import { origins } from './canvas/origin'
import { canvasRealm, drawable as canvasDrawable } from './canvas/surface'
import { webglContexts, type WebGLContextBase } from '../webgl/index'

const TOKEN = Symbol('token')
const KINDS = ['2d', 'bitmaprenderer', 'webgl', 'webgl2', 'webgpu']

type OffscreenContext = OffscreenContext2d | WebGLContextBase

export interface OwnSurface extends Surface {
  resize(width: number, height: number): void
  attach?(placeholder: number): void
}

export const offscreen = {
  surface(_width: number, _height: number): OwnSurface {
    throw new DOMException('OffscreenCanvas is not available here', 'NotSupportedError')
  },
  async decode(_blob: Blob): Promise<[unknown, number, number]> {
    throw new DOMException('The source image could not be decoded', 'InvalidStateError')
  },
}

export const placeholders = {} as {
  canvas(width: number, height: number, placeholder: number): OffscreenCanvas
}

export interface OffscreenNative extends CanvasNative {
  resize(id: number, width: number, height: number): void
  release(id: number): void
  taint(id: number): void
  attach(id: number, placeholder: number): void
  present(): void
  parseColor(text: string): ArrayLike<number> | null
  canvasLimits(): ArrayLike<number>
}

export function useOffscreenNative(native: OffscreenNative): void {
  origins.onTaint((canvas) => {
    const surface = (canvas as { [SURFACE]?: Surface })[SURFACE]
    if (surface?.native === native) native.taint(surface.id)
  })
  canvasRealm.parseColor = (text) => native.parseColor(text)
  canvasRealm.limits = () => native.canvasLimits()
  let next = 0
  const released = new FinalizationRegistry<number>((id) => native.release(id))
  offscreen.surface = (width, height) => {
    const id = next++
    native.resize(id, width, height)
    const surface = { id, native, resize: (w: number, h: number) => native.resize(id, w, h), attach: (placeholder: number) => native.attach(id, placeholder) }
    released.register(surface, id)
    return surface
  }
}

function dimension(value: unknown): number {
  const n = Math.trunc(Number(value))
  if (!Number.isFinite(n) || n < 0 || n > Number.MAX_SAFE_INTEGER) {
    throw new TypeError(`The size ${String(value)} is outside the range of an unsigned long long.`)
  }
  return n
}

export class OffscreenCanvas extends EventTarget {
  #width: number
  #height: number
  #surface: OwnSurface | null
  #context: OffscreenContext | null = null
  #placeholder: number | null = null

  constructor(width: number, height: number) {
    super()
    this.#width = dimension(width)
    this.#height = dimension(height)
    this.#surface = offscreen.surface(this.#width, this.#height)
  }

  get [SURFACE](): Surface {
    return this.#live()
  }

  get width(): number {
    return this.#width
  }
  set width(value: number) {
    this.#width = dimension(value)
    this.#resized()
  }

  get height(): number {
    return this.#height
  }
  set height(value: number) {
    this.#height = dimension(value)
    this.#resized()
  }

  getContext(type: '2d', options?: unknown): OffscreenContext2d | null
  getContext(type: string, options?: unknown): OffscreenContext | null
  getContext(type: string, options?: unknown): OffscreenContext | null {
    const kind = String(type)
    if (!KINDS.includes(kind)) throw new TypeError(`'${kind}' is not a valid offscreen rendering context type`)
    this.#live()
    const context = this.#contextOf(kind, options)
    this.#context ??= context
    return context
  }

  #contextOf(kind: string, options: unknown): OffscreenContext | null {
    if (kind === '2d') return webglContexts.has(this) ? null : canvases.context(this, OffscreenContext2d)
    if (kind === 'webgl' || kind === 'webgl2') return canvases.has(this) ? null : webglContexts.of(this, kind, options)
    return null
  }

  transferToImageBitmap(): ImageBitmap {
    this.#live()
    if (!this.#context) throw new DOMException('The OffscreenCanvas has no rendering context', 'InvalidStateError')
    const bitmap = copyOf(this, [0, 0, this.#width, this.#height])
    this.#wipe()
    return bitmap
  }

  #wipe(): void {
    if (webglContexts.has(this)) {
      canvases.flush()
      this.#live().resize(this.#width, this.#height)
    } else canvases.wipe(this)
  }

  async convertToBlob(options: { type?: string; quality?: number } = {}): Promise<Blob> {
    this.#live()
    if (!this.#width || !this.#height) throw new DOMException('The OffscreenCanvas has no pixels', 'IndexSizeError')
    origins.check(this, "Failed to execute 'convertToBlob' on 'OffscreenCanvas': A tainted OffscreenCanvas may not be exported.")
    const webgl = webglContexts.png(this)
    if (webgl !== undefined) {
      if (!webgl) throw new DOMException('The OffscreenCanvas could not be encoded', 'EncodingError')
      return new Blob([webgl], { type: 'image/png' })
    }
    const url = canvases.toDataURL(this, String(options.type ?? 'image/png'))
    const mime = /^data:([^;,]*)/.exec(url)?.[1] || 'image/png'
    const bytes = unbase64(url.slice(url.indexOf(',') + 1))
    if (!bytes) throw new DOMException('The OffscreenCanvas could not be encoded', 'EncodingError')
    return new Blob([bytes], { type: mime })
  }

  #live(): OwnSurface {
    if (!this.#surface) throw new DOMException('The OffscreenCanvas has been transferred', 'InvalidStateError')
    return this.#surface
  }

  #resized(): void {
    this.#live().resize(this.#width, this.#height)
    canvases.resized(this)
    webglContexts.resized(this)
  }

  static {
    const write = (canvas: OffscreenCanvas): unknown[] => {
      if (!inTransfer(canvas)) throw new DOMException('An OffscreenCanvas could not be cloned because it was not transferred.', 'DataCloneError')
      return [canvas.#width, canvas.#height, canvas.#placeholder]
    }
    const linked = (width: number, height: number, placeholder: number | null): OffscreenCanvas => {
      const canvas = new OffscreenCanvas(width, height)
      canvas.#placeholder = placeholder
      if (placeholder !== null) canvas.#surface!.attach?.(placeholder)
      return canvas
    }
    const revive = ([width, height, placeholder]: readonly unknown[]): OffscreenCanvas =>
      linked(width as number, height as number, placeholder as number | null)
    serializable(OffscreenCanvas, 'OffscreenCanvas', write, revive)
    placeholders.canvas = linked
    transferable(OffscreenCanvas, {
      check(canvas) {
        if (!canvas.#surface) throw new DOMException('An OffscreenCanvas could not be transferred because it was detached.', 'DataCloneError')
        if (canvas.#context) throw new DOMException('An OffscreenCanvas could not be transferred because it had a rendering context.', 'InvalidStateError')
      },
      detach(canvas) {
        canvas.#surface = null
        canvas.#width = canvas.#height = 0
      },
    })
  }
}
defineHandlers(OffscreenCanvas.prototype, ['contextlost', 'contextrestored'])
tag(OffscreenCanvas)

export const bitmaps = {} as {
  canvas(bitmap: ImageBitmap): OffscreenCanvas | null
  premultiplied(bitmap: ImageBitmap): boolean
}

export class ImageBitmap {
  #canvas: OffscreenCanvas | null
  readonly #premultiplied: boolean

  constructor(token: symbol, canvas: OffscreenCanvas, premultiplied: boolean) {
    if (token !== TOKEN) throw new TypeError('Illegal constructor')
    this.#canvas = canvas
    this.#premultiplied = premultiplied
  }

  get width(): number {
    return this.#canvas?.width ?? 0
  }

  get height(): number {
    return this.#canvas?.height ?? 0
  }

  close(): void {
    this.#canvas = null
  }

  static {
    bitmaps.canvas = (b) => b.#canvas
    bitmaps.premultiplied = (b) => b.#premultiplied
    const open = (b: ImageBitmap): OffscreenCanvas => {
      if (!b.#canvas) throw new DOMException('An ImageBitmap could not be cloned because it was closed.', 'DataCloneError')
      return b.#canvas
    }
    const write = (b: ImageBitmap): unknown[] => {
      if (!origins.canvasClean(open(b))) throw new DOMException('Non-origin-clean ImageBitmap cannot be cloned.', 'DataCloneError')
      const { width, height } = open(b)
      return [width, height, canvases.pixels(open(b), 0, 0, width, height), b.#premultiplied]
    }
    const revive = ([width, height, rgba, premultiplied]: readonly unknown[]): ImageBitmap => {
      const canvas = new OffscreenCanvas(width as number, height as number)
      const pixels = rgba as Uint8Array
      const data = new Uint8ClampedArray(pixels.buffer, pixels.byteOffset, pixels.length)
      context2d(canvas).putImageData(new ImageData(data, canvas.width, canvas.height), 0, 0)
      return new ImageBitmap(TOKEN, canvas, premultiplied as boolean)
    }
    serializable(ImageBitmap, 'ImageBitmap', write, revive)
    transferable(ImageBitmap, { check: open, detach: (b) => b.close() })
  }
}
tag(ImageBitmap)

function context2d(canvas: OffscreenCanvas): OffscreenContext2d {
  const context = canvas.getContext('2d')
  if (!context) throw new DOMException(`A ${canvas.width}x${canvas.height} bitmap is larger than a canvas can be`, 'InvalidStateError')
  return context
}

interface Copy {
  readonly flip?: boolean
  readonly size?: readonly [number, number]
  readonly premultiplied?: boolean
}

function copyOf(image: unknown, [x, y, w, h]: readonly number[], { flip = false, size = [w!, h!], premultiplied = false }: Copy = {}): ImageBitmap {
  const canvas = new OffscreenCanvas(Math.max(1, size[0]), Math.max(1, size[1]))
  const context = context2d(canvas)
  if (flip) {
    context.translate(0, canvas.height)
    context.scale(1, -1)
  }
  context.drawImage(image, x!, y!, w!, h!, 0, 0, canvas.width, canvas.height)
  return new ImageBitmap(TOKEN, canvas, premultiplied)
}

interface Options {
  imageOrientation?: string
  premultiplyAlpha?: string
  colorSpaceConversion?: string
  resizeWidth?: number
  resizeHeight?: number
  resizeQuality?: string
}

interface Sized {
  readonly width: number
  readonly height: number
}

async function drawable(source: unknown): Promise<[unknown, number, number]> {
  if (source instanceof ImageBitmap) {
    const canvas = bitmaps.canvas(source)
    if (!canvas) throw new DOMException('The image bitmap is closed', 'InvalidStateError')
    return [canvas, canvas.width, canvas.height]
  }
  if (source instanceof ImageData) {
    const canvas = new OffscreenCanvas(source.width, source.height)
    context2d(canvas).putImageData(source, 0, 0)
    return [canvas, source.width, source.height]
  }
  if (source instanceof Blob) return offscreen.decode(source)
  const local = (source as { localName?: string } | null)?.localName
  if (local === 'img') {
    // as Chrome: an image not loaded yet (or without a src) is not usable, it is not waited for
    const usable = canvasDrawable(source)?.usable
    if (usable === 'broken') throw new DOMException("Failed to execute 'createImageBitmap' on 'Window': The HTMLImageElement provided is in the 'broken' state.", 'InvalidStateError')
    const img = source as { naturalWidth: number; naturalHeight: number }
    if (usable !== 'yes' || !img.naturalWidth || !img.naturalHeight) throw new DOMException("Failed to execute 'createImageBitmap' on 'Window': The image source is not usable.", 'InvalidStateError')
    return [source, img.naturalWidth, img.naturalHeight]
  }
  if (local === 'canvas' || source instanceof OffscreenCanvas) {
    const { width, height } = source as Sized
    if (!width || !height) throw new DOMException('The source canvas is empty', 'InvalidStateError')
    return [source, width, height]
  }
  if (local === 'video') throw new DOMException('createImageBitmap of a <video> is not supported', 'NotSupportedError')
  // other sources that stand for a canvas (a VideoFrame)
  const resolved = canvasSources.resolve(source)
  if (resolved !== source) return drawable(resolved)
  throw new TypeError('createImageBitmap: the source is not an image')
}

export async function createImageBitmap(source: unknown, ...args: unknown[]): Promise<ImageBitmap> {
  const cropped = args.length >= 4
  const options = ((cropped ? args[4] : args[0]) ?? {}) as Options
  const [sx, sy, sw, sh] = (cropped ? args.slice(0, 4) : []).map(Number) as number[]
  if (cropped && (!sw || !sh)) throw new RangeError('createImageBitmap: the crop width or height is 0')
  if (options.resizeWidth === 0 || options.resizeHeight === 0) throw new DOMException('createImageBitmap: a resize size is 0', 'InvalidStateError')
  const [image, width, height] = await drawable(source)
  const rect = cropped ? [sw! < 0 ? sx! + sw! : sx!, sh! < 0 ? sy! + sh! : sy!, Math.abs(sw!), Math.abs(sh!)] : [0, 0, width, height]
  const [, , w, h] = rect as [number, number, number, number]
  const outW = Math.round(options.resizeWidth ?? (options.resizeHeight ? (w * options.resizeHeight) / h : w))
  const outH = Math.round(options.resizeHeight ?? (options.resizeWidth ? (h * options.resizeWidth) / w : h))
  return copyOf(image, rect, { flip: options.imageOrientation === 'flipY', size: [outW, outH], premultiplied: options.premultiplyAlpha === 'premultiply' })
}

const resolveBefore = canvasSources.resolve
canvasSources.resolve = (image) => (image instanceof ImageBitmap ? (bitmaps.canvas(image) as unknown) : resolveBefore(image))

// a pattern holds the source's pixels as they are now (HTML): a canvas or an <img> is copied (the <img> could take
// another src later; its copy is tainted, or not, by the drawImage that makes it)
canvasSources.snapshot = (image) => {
  const local = (image as { localName?: string } | null)?.localName
  if (local !== 'canvas' && local !== 'img' && !(image instanceof OffscreenCanvas)) return image
  const natural = image as { naturalWidth: number; naturalHeight: number }
  const { width, height } = local === 'img' ? { width: natural.naturalWidth, height: natural.naturalHeight } : (image as Sized)
  if (!width || !height) return image
  const copy = new OffscreenCanvas(width, height)
  const context = copy.getContext('2d')
  if (!context) return image
  context.drawImage(image, 0, 0)
  canvases.flush()
  return copy
}
