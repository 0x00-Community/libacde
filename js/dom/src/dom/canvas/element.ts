import { Blob } from '../../core/blob'
import { base64, unbase64 } from '../../core/encoding'
import { DOMException } from '../../core/exception'
import { host } from '../../core/host'
import { URL } from '../../core/url'
import { contexts as gpuContexts, type GPUCanvasContext } from '../../gpu/index'
import { webglContexts, type WebGLContextBase } from '../../webgl/index'
import { ATTRIBUTE_CHANGED, setAttribute } from '../element'
import { createHtml, HTMLElement, register } from '../html'
import { dom, ID } from '../realm'
import { origins } from './origin'
import { offscreen, placeholders, type OffscreenCanvas } from '../bitmap'
import { CanvasContext2d, canvases, SURFACE, type CanvasElement, type Surface } from '../canvas'

const transferred = new WeakSet<object>()

function canvasSide(text: string | null, fallback: number): number {
  const n = parseInt(text ?? '', 10)
  return Number.isNaN(n) || n < 0 ? fallback : n
}

export class HTMLCanvasElement extends HTMLElement {
  #width = -1
  #height = -1

  get width(): number {
    if (this.#width < 0) this.#width = canvasSide(dom.getAttribute(this[ID], 'width'), 300)
    return this.#width
  }
  set width(value: number) {
    this.#controlled()
    setAttribute(this, 'width', String(Math.max(0, Math.trunc(Number(value)) || 0)))
  }

  get height(): number {
    if (this.#height < 0) this.#height = canvasSide(dom.getAttribute(this[ID], 'height'), 150)
    return this.#height
  }
  set height(value: number) {
    this.#controlled()
    setAttribute(this, 'height', String(Math.max(0, Math.trunc(Number(value)) || 0)))
  }

  get [SURFACE](): Surface {
    return { id: this[ID], native: dom }
  }

  override [ATTRIBUTE_CHANGED](name: string, value: string | null): void {
    super[ATTRIBUTE_CHANGED](name, value)
    if (name === 'width' || name === 'height') {
      this.#width = -1
      this.#height = -1
      canvases.resized(this as unknown as CanvasElement)
      webglContexts.resized(this)
    }
  }

  getContext(type: string, options?: unknown): CanvasContext2d | GPUCanvasContext | WebGLContextBase | null {
    this.#controlled()
    const kind = String(type)
    const webgl = webglContexts.has(this)
    if (kind === '2d') return gpuContexts.has(this) || webgl ? null : canvases.context(this as unknown as CanvasElement, CanvasContext2d)
    if (kind === 'webgpu') return canvases.has(this as unknown as CanvasElement) || webgl ? null : gpuContexts.of(this, this[ID])
    if (kind === 'webgl' || kind === 'experimental-webgl' || kind === 'webgl2') {
      if (canvases.has(this as unknown as CanvasElement) || gpuContexts.has(this)) return null
      return webglContexts.of(this, kind === 'webgl2' ? 'webgl2' : 'webgl', options)
    }
    return null
  }

  toDataURL(type = 'image/png', _quality?: number): string {
    this.#exportable('toDataURL')
    const webgl = webglContexts.png(this)
    if (webgl !== undefined) return webgl ? `data:image/png;base64,${base64(webgl)}` : 'data:,'
    return gpuContexts.dataURL(this) ?? canvases.toDataURL(this as unknown as CanvasElement, String(type))
  }

  toBlob(callback: (blob: Blob | null) => void, type = 'image/png', quality?: number): void {
    this.#exportable('toBlob')
    const webgl = webglContexts.png(this)
    if (webgl !== undefined) {
      host.setTimer(0, () => callback(webgl ? new Blob([webgl], { type: 'image/png' }) : null))
      return
    }
    const png = gpuContexts.png(this)
    if (png) {
      png.then((bytes) => callback(new Blob([bytes], { type: 'image/png' })), () => callback(null))
      return
    }
    const url = this.toDataURL(type, quality)
    if (url === 'data:,') {
      host.setTimer(0, () => callback(null))
      return
    }
    const comma = url.indexOf(',')
    const mime = /^data:([^;,]*)/.exec(url)?.[1] || 'image/png'
    const bytes = comma < 0 ? null : unbase64(url.slice(comma + 1))
    host.setTimer(0, () => callback(bytes ? new Blob([bytes], { type: mime }) : null))
  }

  transferControlToOffscreen(): OffscreenCanvas {
    this.#controlled()
    if (canvases.has(this as unknown as CanvasElement) || gpuContexts.has(this) || webglContexts.has(this)) {
      throw new DOMException('The canvas has a rendering context', 'InvalidStateError')
    }
    transferred.add(this)
    origins.transferred(this, this[ID])
    return placeholders.canvas(this.width, this.height, this[ID])
  }

  #clean(): boolean {
    const placeholder = origins.placeholderOf(this)
    return placeholder === undefined ? origins.canvasClean(this) : dom.placeholderClean(placeholder)
  }

  #exportable(what: string): void {
    if (!this.#clean()) throw new DOMException(`Failed to execute '${what}' on 'HTMLCanvasElement': Tainted canvases may not be exported.`, 'SecurityError')
  }

  #controlled(): void {
    if (transferred.has(this)) throw new DOMException('The canvas control has been transferred to an OffscreenCanvas', 'InvalidStateError')
  }

  captureStream(frameRate?: number): unknown {
    if (!this.#clean()) throw new DOMException("Failed to execute 'captureStream' on 'HTMLCanvasElement': Canvas is not origin-clean.", 'SecurityError')
    return canvasCapture.stream(this, frameRate)
  }
}
register(HTMLCanvasElement, 'canvas')

export const canvasCapture = {
  stream(_canvas: HTMLCanvasElement, _frameRate?: number): unknown {
    throw new DOMException('captureStream is not supported', 'NotSupportedError')
  },
}

export function useElementSurfaces(): void {
  offscreen.surface = (width, height) => {
    const canvas = createHtml('canvas') as unknown as HTMLCanvasElement
    const resize = (w: number, h: number): void => {
      canvas.width = w
      canvas.height = h
    }
    resize(width, height)
    return { ...canvas[SURFACE], resize }
  }
  offscreen.decode = async (blob) => {
    const url = URL.createObjectURL(blob)
    try {
      const img = createHtml('img') as unknown as { src: string; decode(): Promise<void>; naturalWidth: number; naturalHeight: number }
      img.src = url
      await img.decode().catch(() => {
        throw new DOMException('The source image could not be decoded', 'InvalidStateError')
      })
      return [img, img.naturalWidth, img.naturalHeight]
    } finally {
      URL.revokeObjectURL(url)
    }
  }
}
