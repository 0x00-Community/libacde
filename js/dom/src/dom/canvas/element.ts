import { Blob } from '../../core/blob'
import { base64, unbase64 } from '../../core/encoding'
import { DOMException } from '../../core/exception'
import { host } from '../../core/host'
import { URL } from '../../core/url'
import { contexts as gpuContexts, type GPUCanvasContext } from '../../gpu/index'
import { webglContexts, type WebGLContextBase } from '../../webgl/index'
import { ATTRIBUTE_CHANGED, setAttribute } from '../element'
import { createHtml, HTMLElement, register } from '../html'
import { dom, idOf } from '../realm'
import { exportQuality } from './surface'
import { offscreen, placeholders, type OffscreenCanvas } from '../bitmap'
import { CanvasContext2d, canvases, SURFACE, type CanvasElement, type Surface } from '../canvas'

const transferred = new WeakSet<object>()

export class HTMLCanvasElement extends HTMLElement {
  get width(): number {
    const n = parseInt(dom.getAttribute(idOf(this), 'width') ?? '', 10)
    return Number.isNaN(n) || n < 0 ? 300 : n
  }
  set width(value: number) {
    this.#controlled()
    setAttribute(this, 'width', String(Math.max(0, Math.trunc(Number(value)) || 0)))
  }

  get height(): number {
    const n = parseInt(dom.getAttribute(idOf(this), 'height') ?? '', 10)
    return Number.isNaN(n) || n < 0 ? 150 : n
  }
  set height(value: number) {
    this.#controlled()
    setAttribute(this, 'height', String(Math.max(0, Math.trunc(Number(value)) || 0)))
  }

  get [SURFACE](): Surface {
    return { id: idOf(this), native: dom }
  }

  override [ATTRIBUTE_CHANGED](name: string, value: string | null): void {
    super[ATTRIBUTE_CHANGED](name, value)
    if (name === 'width' || name === 'height') {
      canvases.resized(this as unknown as CanvasElement)
      webglContexts.resized(this)
    }
  }

  getContext(type: string, options?: unknown): CanvasContext2d | GPUCanvasContext | WebGLContextBase | null {
    this.#controlled()
    const kind = String(type)
    const webgl = webglContexts.has(this)
    if (kind === '2d') return gpuContexts.has(this) || webgl ? null : canvases.context(this as unknown as CanvasElement, CanvasContext2d)
    if (kind === 'webgpu') return canvases.has(this as unknown as CanvasElement) || webgl ? null : gpuContexts.of(this, idOf(this))
    if (kind === 'webgl' || kind === 'experimental-webgl' || kind === 'webgl2') {
      if (canvases.has(this as unknown as CanvasElement) || gpuContexts.has(this)) return null
      return webglContexts.of(this, kind === 'webgl2' ? 'webgl2' : 'webgl', options)
    }
    return null
  }

  toDataURL(type = 'image/png', quality?: unknown): string {
    const kind = String(type), level = exportQuality(quality)
    const encoded = webglContexts.encode(this, kind, level) ?? gpuContexts.encode(this, kind, level)
    if (encoded !== undefined) return encoded ? `data:${encoded.type};base64,${base64(encoded.bytes)}` : 'data:,'
    return canvases.toDataURL(this as unknown as CanvasElement, kind, level)
  }

  toBlob(callback: (blob: Blob | null) => void, type = 'image/png', quality?: unknown): void {
    const kind = String(type), level = exportQuality(quality)
    const webgl = webglContexts.encode(this, kind, level)
    if (webgl !== undefined) {
      host.setTimer(0, () => callback(webgl ? new Blob([webgl.bytes], { type: webgl.type }) : null))
      return
    }
    const gpu = gpuContexts.encodeAsync(this, kind, level)
    if (gpu) {
      gpu.then((encoded) => callback(encoded ? new Blob([encoded.bytes], { type: encoded.type }) : null), () => callback(null))
      return
    }
    const url = canvases.toDataURL(this as unknown as CanvasElement, kind, level)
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
    return placeholders.canvas(this.width, this.height, idOf(this))
  }

  #controlled(): void {
    if (transferred.has(this)) throw new DOMException('The canvas control has been transferred to an OffscreenCanvas', 'InvalidStateError')
  }

  captureStream(frameRate?: number): unknown {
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
