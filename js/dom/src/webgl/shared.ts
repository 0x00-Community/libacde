import { DOMException } from '../core/exception'
import { bitmaps, ImageBitmap } from '../dom/bitmap'
import { VideoFrame, videoFrames } from '../dom/videoframe'
import { ImageData } from '../core/imagedata'
import { canvases, SURFACE, type Surface } from '../dom/canvas'
import { sourceClean } from '../dom/canvas/surface'
import { ID } from '../dom/realm'
import { WEBGL1, WEBGL2 } from './constants'
import type { WebGLContextBase } from './context'
import type { WebglNative } from './index'
import type { WebGLObject } from './objects'

export let webglNative: WebglNative = null as unknown as WebglNative

export function useWebglNative(webgl: WebglNative): void {
  webglNative = webgl
}

export let webglEpoch = 0

export function nextWebglEpoch(): void {
  webglEpoch++
}

export const webglToken = Symbol('token')
export const webglObjectId = Symbol('object')
export const webglOwner = Symbol('owner')
export const webglGeneration = Symbol('generation')
export const webglContextId = Symbol('context')
export const webglUniform = Symbol('uniform')

export type Base = WebGLContextBase

export interface CanvasLike {
  readonly width: number
  readonly height: number
  readonly [SURFACE]: Surface
}

export type View = ArrayBufferView | ArrayBuffer
export type Uniform = Float32Array | Int32Array | Uint32Array | ArrayLike<number>

export const webglEnums = { ...WEBGL1, ...WEBGL2 }

export function webglBytes(data: View | null | undefined, offset = 0, length = 0): Uint8Array | null {
  if (data == null) return null
  if (data instanceof ArrayBuffer || (typeof SharedArrayBuffer !== 'undefined' && data instanceof SharedArrayBuffer)) return new Uint8Array(data as ArrayBuffer)
  if (!ArrayBuffer.isView(data)) throw new TypeError('expected an ArrayBufferView')
  const size = (data as unknown as { BYTES_PER_ELEMENT?: number }).BYTES_PER_ELEMENT ?? 1
  const count = data.byteLength / size
  if (offset > count) return null
  const n = length ? length : count - offset
  if (offset + n > count) return null
  return new Uint8Array(data.buffer, data.byteOffset + offset * size, n * size)
}

export function webglTyped<T extends Float32Array | Int32Array | Uint32Array>(
  Kind: { new (v: ArrayLike<number> | ArrayBufferLike, o?: number, n?: number): T; BYTES_PER_ELEMENT: number }, data: Uniform, offset = 0, length = 0,
): T {
  const array = data instanceof Kind ? data : new Kind(Array.from(data as ArrayLike<number>))
  const count = length || array.length - offset
  return new Kind(array.buffer, array.byteOffset + offset * Kind.BYTES_PER_ELEMENT, Math.max(0, count))
}

export function webglSource(source: unknown): [number, number, number, Uint8Array | null] | null {
  if (!(source instanceof ImageData) && !sourceClean(source)) throw new DOMException("Failed to execute 'texImage2D' on 'WebGLRenderingContext': The image element contains cross-origin data, and may not be loaded.", 'SecurityError')
  canvases.flush()
  if (source instanceof ImageBitmap) {
    const canvas = bitmaps.canvas(source)
    if (!canvas) throw new DOMException('The image bitmap is closed', 'InvalidStateError')
    return [bitmaps.premultiplied(source) ? 3 : 2, canvas[SURFACE].id, 0, null]
  }
  if (source instanceof ImageData) return [1, source.width, source.height, new Uint8Array(source.data.buffer, source.data.byteOffset, source.data.byteLength)]
  if (source instanceof VideoFrame) {
    const canvas = videoFrames.canvas(source)
    if (!canvas) throw new DOMException('The VideoFrame has been closed', 'InvalidStateError')
    return [2, (canvas as unknown as Record<symbol, number>)[ID] ?? 0, 0, null]
  }
  if (source && typeof source === 'object' && SURFACE in source) return [0, (source as CanvasLike)[SURFACE].id, 0, null]
  if (source && typeof source === 'object' && ID in source) return [0, (source as Record<symbol, number>)[ID] ?? 0, 0, null]
  return null
}

export function isWebglSampler(type: number): boolean {
  return [
    webglEnums.SAMPLER_2D, webglEnums.SAMPLER_CUBE, webglEnums.SAMPLER_3D, webglEnums.SAMPLER_2D_SHADOW, webglEnums.SAMPLER_2D_ARRAY,
    webglEnums.SAMPLER_2D_ARRAY_SHADOW, webglEnums.SAMPLER_CUBE_SHADOW, webglEnums.INT_SAMPLER_2D, webglEnums.INT_SAMPLER_3D, webglEnums.INT_SAMPLER_CUBE,
    webglEnums.INT_SAMPLER_2D_ARRAY, webglEnums.UNSIGNED_INT_SAMPLER_2D, webglEnums.UNSIGNED_INT_SAMPLER_3D, webglEnums.UNSIGNED_INT_SAMPLER_CUBE,
    webglEnums.UNSIGNED_INT_SAMPLER_2D_ARRAY,
  ].includes(type)
}

export const webglHooks = {} as {
  objects(gl: WebGLContextBase, id: number): WebGLObject | null
  wrap<T extends WebGLObject>(gl: WebGLContextBase, Kind: new (token: symbol, owner: Base, id: number) => T, id: number | null): T | null
  id<T extends WebGLObject>(gl: WebGLContextBase, object: T | null | undefined, Kind: abstract new (...args: never[]) => T): number | undefined
  shaderTypes(gl: WebGLContextBase): Map<number, number>
  draw(gl: WebGLContextBase, mode: number, first: number, count: number, instances: number, type: number, offset: number): void
  webgl2(gl: WebGLContextBase): boolean
}

export const contextHooks = {} as {
  present(gl: WebGLContextBase): boolean
  drawn(gl: WebGLContextBase): boolean
  pixels(gl: WebGLContextBase): { width: number; height: number; rgba: Uint8Array } | null
  png(gl: WebGLContextBase): Uint8Array | null
  resize(gl: WebGLContextBase): void
  lose(gl: WebGLContextBase): void
  restore(gl: WebGLContextBase): void
  id(gl: WebGLContextBase): number
  request?: () => void
}

export const webglByCanvas = new WeakMap<object, WebGLContextBase>()
export const webglLive = new Set<WebGLContextBase>()
