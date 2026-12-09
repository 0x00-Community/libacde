import { fire, type EventTarget } from '../core/event'
import { canvasSources, canvasVersions, SURFACE } from '../dom/canvas'
import { gpuFrames } from '../gpu/frames'
import { type WebGLContextBase, WebGLRenderingContext } from './context'
import { WebGL2RenderingContext } from './webgl2'
import {
  WebGLActiveInfo, WebGLBuffer, WebGLContextEvent, WebGLFramebuffer, WebGLObject, WebGLProgram, WebGLQuery, WebGLRenderbuffer, WebGLSampler, WebGLShader,
  WebGLShaderPrecisionFormat, WebGLSync, WebGLTexture, WebGLTransformFeedback, WebGLUniformLocation, WebGLVertexArrayObject,
} from './objects'
import {
  type CanvasLike, contextHooks, nextWebglEpoch, useWebglNative, webglByCanvas as byCanvas, webglLive as live, webglNative as native,
  webglToken as TOKEN,
} from './shared'

export interface WebglNative {
  create(surface: number, webgl2: boolean, attributes: object, width: number, height: number): number | null
  release(context: number): void
  present(context: number): boolean
  done(): void
  inFlight(atLeast: number): number
  pixels(context: number): { width: number; height: number; rgba: Uint8Array } | null
  onLost(callback: (context: number) => void): void
  watch?(callback: (kind: 'lost' | 'restored') => void): void
  texImageSource(...args: unknown[]): void
  error(context: number, code: number): void
  uniform(...args: unknown[]): void
  draw(...args: unknown[]): void
  clear(context: number, mask: number): void
  readPixels(...args: unknown[]): void
  encode(context: number, type: string, quality: number): { type: string; bytes: Uint8Array } | null
  resize(context: number, width: number, height: number): void
  getError(context: number): number
  [name: string]: ((...args: any[]) => any) | undefined
}

export * from './objects'
export { WebGL2RenderingContext } from './webgl2'
export { WebGLContextBase, WebGLRenderingContext } from './context'
export { contextHooks } from './shared'

export const webglContexts = {
  has(canvas: object): boolean {
    return byCanvas.has(canvas)
  },
  of(canvas: CanvasLike, kind: 'webgl' | 'webgl2', options: unknown): WebGLContextBase | null {
    const webgl2 = kind === 'webgl2'
    const existing = byCanvas.get(canvas)
    if (existing) return (existing instanceof WebGL2RenderingContext) === webgl2 ? existing : null
    if (!native) return null
    const o = (options && typeof options === 'object' ? options : {}) as Record<string, unknown>
    const flag = (name: string, value: boolean) => (o[name] === undefined ? value : !!o[name])
    const attributes = {
      alpha: flag('alpha', true),
      depth: flag('depth', true),
      stencil: flag('stencil', false),
      antialias: flag('antialias', true),
      premultipliedAlpha: flag('premultipliedAlpha', true),
      preserveDrawingBuffer: flag('preserveDrawingBuffer', false),
      powerPreference: typeof o.powerPreference === 'string' ? o.powerPreference : 'default',
      failIfMajorPerformanceCaveat: flag('failIfMajorPerformanceCaveat', false),
      desynchronized: flag('desynchronized', false),
      xrCompatible: false,
    }
    const id = native.create(canvas[SURFACE].id, webgl2, attributes, Math.max(1, canvas.width), Math.max(1, canvas.height))
    if (id == null) {
      fire(canvas as unknown as EventTarget, new WebGLContextEvent('webglcontextcreationerror', { statusMessage: 'no GPU' }))
      return null
    }
    const Kind = webgl2 ? WebGL2RenderingContext : WebGLRenderingContext
    const gl = new Kind(TOKEN, canvas, id, webgl2, attributes)
    byCanvas.set(canvas, gl)
    live.add(gl)
    return gl
  },
  resized(canvas: object): void {
    const gl = byCanvas.get(canvas)
    if (gl) contextHooks.resize(gl)
  },
  present(): void {
    let shown = false
    for (const gl of live) {
      if (!contextHooks.present(gl)) continue
      shown = true
      canvasVersions.bump(gl.canvas)
    }
    if (shown) native.done()
  },
  endTask(): void {
    nextWebglEpoch()
  },
  drawn(): boolean {
    for (const gl of live) if (contextHooks.drawn(gl)) return true
    return false
  },
  pixels(canvas: object): { width: number; height: number; rgba: Uint8Array } | null | undefined {
    const gl = byCanvas.get(canvas)
    return gl && contextHooks.pixels(gl)
  },
  encode(canvas: object, type: string, quality: number): { type: string; bytes: Uint8Array } | null | undefined {
    const gl = byCanvas.get(canvas)
    return gl && contextHooks.encode(gl, type, quality)
  },
}

export function installWebgl(webgl: WebglNative, request?: () => void): Record<string, unknown> {
  useWebglNative(webgl)
  gpuFrames.counted((atLeast) => native.inFlight(atLeast))
  contextHooks.request = request
  canvasSources.present = (canvas) => {
    const gl = byCanvas.get(canvas)
    if (gl) contextHooks.present(gl)
  }
  native.onLost((id) => {
    for (const gl of live) if (contextHooks.id(gl) === id) contextHooks.lose(gl)
  })
  native.watch?.((kind) => {
    if (kind === 'restored') for (const gl of live) contextHooks.restore(gl)
  })
  return {
    WebGLRenderingContext,
    WebGL2RenderingContext,
    WebGLObject,
    WebGLBuffer,
    WebGLTexture,
    WebGLFramebuffer,
    WebGLRenderbuffer,
    WebGLShader,
    WebGLProgram,
    WebGLUniformLocation,
    WebGLActiveInfo,
    WebGLShaderPrecisionFormat,
    WebGLVertexArrayObject,
    WebGLQuery,
    WebGLSampler,
    WebGLSync,
    WebGLTransformFeedback,
    WebGLContextEvent,
  }
}
