import { guard } from '../core/exception'
import { constants, tag } from '../core/host'
import { WEBGL1, WEBGL2 } from './constants'
import { WebGLContextBase } from './context'
import { webglVertexArrays } from './vertexarrays'
import {
  WebGLBuffer, type WebGLObject, WebGLProgram, WebGLQuery, WebGLSampler, WebGLSync, WebGLTexture, WebGLTransformFeedback, type WebGLUniformLocation,
  WebGLVertexArrayObject,
} from './objects'
import {
  contextHooks, type Uniform, type View, webglBytes as bytesOf, webglContextId as CONTEXT, webglEnums as C, webglEpoch as epoch, webglHooks,
  webglNative as native, webglSource as sourceOf, webglTyped as typed,
} from './shared'

export class WebGL2RenderingContext extends WebGLContextBase {
  #error(code: number): void {
    native.error(contextHooks.id(this), code)
  }
  #id<T extends WebGLObject>(object: T | null | undefined, Kind: abstract new (...args: never[]) => T): number | undefined {
    return webglHooks.id(this, object, Kind)
  }

  bindBufferBase(target: number, index: number, buffer: WebGLBuffer | null): void {
    const id = this.#id(buffer, WebGLBuffer)
    if (id !== undefined) (this[CONTEXT] < 0 ? null : native.bindBufferRange!(this[CONTEXT], target, index, id, 0, -1))
  }
  bindBufferRange(target: number, index: number, buffer: WebGLBuffer | null, offset: number, size: number): void {
    const id = this.#id(buffer, WebGLBuffer)
    if (id !== undefined) (this[CONTEXT] < 0 ? null : native.bindBufferRange!(this[CONTEXT], target, index, id, offset, size))
  }
  copyBufferSubData(read: number, write: number, readOffset: number, writeOffset: number, size: number): void {
    if (this[CONTEXT] >= 0) native.copyBufferSubData!(this[CONTEXT], read, write, readOffset, writeOffset, size)
  }
  getBufferSubData(target: number, offset: number, dst: ArrayBufferView, dstOffset = 0, length = 0): void {
    const bytes = bytesOf(dst, dstOffset, length)
    if (!bytes) return void this.#error(C.INVALID_VALUE)
    if (this[CONTEXT] >= 0) native.getBufferSubData!(this[CONTEXT], target, offset, bytes)
  }
  getIndexedParameter(target: number, index: number): unknown {
    const v = (this[CONTEXT] < 0 ? null : native.indexedParameter!(this[CONTEXT], target, index))
    return v && typeof v === 'object' && 'id' in v ? webglHooks.objects(this, (v as { id: number }).id) : v
  }

  texImage3D(
    target: number, level: number, internal: number, width: number, height: number, depth: number, border: number, format: number, type: number,
    pixels: unknown, srcOffset = 0,
  ): void {
    if (typeof pixels === 'number') return void this.#error(C.INVALID_OPERATION)
    if (pixels != null && !ArrayBuffer.isView(pixels)) return void this.#error(C.INVALID_OPERATION)
    if (this[CONTEXT] >= 0) native.texImage!(
      this[CONTEXT], target, level, internal, width, height, depth, border, format, type, pixels == null ? null : bytesOf(pixels as View, srcOffset),
    )
  }
  texSubImage3D(
    target: number, level: number, x: number, y: number, z: number, width: number, height: number, depth: number, format: number, type: number, pixels: unknown,
    srcOffset = 0,
  ): void {
    if (pixels == null || typeof pixels === 'number') return void this.#error(C.INVALID_OPERATION)
    if (!ArrayBuffer.isView(pixels)) {
      const s = sourceOf(pixels)
      if (!s) throw new TypeError('texSubImage3D: not an image source')
      guard(() => native.texImageSource(contextHooks.id(this), target, level, 0, format, type, s[0], s[1], s[2], s[3], x, y, z))
      return
    }
    if (this[CONTEXT] >= 0) native.texSubImage!(this[CONTEXT], target, level, x, y, z, width, height, depth, format, type, bytesOf(pixels as View, srcOffset))
  }
  texStorage2D(target: number, levels: number, internal: number, width: number, height: number): void {
    if (this[CONTEXT] >= 0) native.texStorage!(this[CONTEXT], target, levels, internal, width, height, 1)
  }
  texStorage3D(target: number, levels: number, internal: number, width: number, height: number, depth: number): void {
    if (this[CONTEXT] >= 0) native.texStorage!(this[CONTEXT], target, levels, internal, width, height, depth)
  }
  copyTexSubImage3D(
    target: number, level: number, xoffset: number, yoffset: number, zoffset: number, x: number, y: number, width: number, height: number,
  ): void {
    if (this[CONTEXT] >= 0) native.copyTexImage!(this[CONTEXT], target, level, 0, xoffset, yoffset, zoffset, x, y, width, height)
  }
  compressedTexImage3D(
    target: number, level: number, internal: number, width: number, height: number, depth: number, border: number, data: View, srcOffset = 0, length = 0,
  ): void {
    if (border !== 0) return void this.#error(C.INVALID_VALUE)
    if (this[CONTEXT] >= 0) native.compressedTexImage!(this[CONTEXT], target, level, internal, width, height, depth, bytesOf(data, srcOffset, length), null)
  }
  compressedTexSubImage3D(
    target: number, level: number, x: number, y: number, z: number, width: number, height: number, depth: number, format: number, data: View, srcOffset = 0,
    length = 0,
  ): void {
    if (this[CONTEXT] >= 0) native.compressedTexImage!(this[CONTEXT], target, level, format, width, height, depth, bytesOf(data, srcOffset, length), x, y, z)
  }
  framebufferTextureLayer(target: number, attachment: number, texture: WebGLTexture | null, level: number, layer: number): void {
    const id = this.#id(texture, WebGLTexture)
    if (id === undefined) return
    if (this[CONTEXT] >= 0) native.framebufferTexture!(this[CONTEXT], target, attachment, 0, id, level, layer)
  }
  invalidateFramebuffer(_target: number, _attachments: number[]): void {}
  invalidateSubFramebuffer(_target: number, _attachments: number[], _x: number, _y: number, _w: number, _h: number): void {}
  readBuffer(src: number): void {
    if (this[CONTEXT] >= 0) native.readBuffer!(this[CONTEXT], src)
  }
  drawBuffers(buffers: Iterable<number>): void {
    if (this[CONTEXT] >= 0) native.drawBuffers!(this[CONTEXT], new Uint8Array(new Uint32Array(Array.from(buffers)).buffer))
  }
  blitFramebuffer(sx0: number, sy0: number, sx1: number, sy1: number, dx0: number, dy0: number, dx1: number, dy1: number, mask: number, filter: number): void {
    contextHooks.request?.()
    if (this[CONTEXT] >= 0) native.blitFramebuffer!(this[CONTEXT], sx0, sy0, sx1, sy1, dx0, dy0, dx1, dy1, mask, filter)
  }
  renderbufferStorageMultisample(target: number, samples: number, internal: number, width: number, height: number): void {
    if (this[CONTEXT] >= 0) native.renderbufferStorage!(this[CONTEXT], target, samples, internal, width, height)
  }
  getInternalformatParameter(target: number, internal: number, name: number): Int32Array | null {
    if (target !== C.RENDERBUFFER) {
      this.#error(C.INVALID_ENUM)
      return null
    }
    if (name !== C.SAMPLES) {
      this.#error(C.INVALID_ENUM)
      return null
    }
    const integer = [
      C.R8I, C.R8UI, C.R16I, C.R16UI, C.R32I, C.R32UI, C.RG8I, C.RG8UI, C.RG16I, C.RG16UI, C.RG32I, C.RG32UI, C.RGBA8I, C.RGBA8UI, C.RGBA16I, C.RGBA16UI,
      C.RGBA32I, C.RGBA32UI, C.RGB10_A2UI,
    ].includes(internal)
    return new Int32Array(integer ? [] : [4])
  }
  getFragDataLocation(program: WebGLProgram, name: string): number {
    const id = this.#id(program, WebGLProgram)
    return id ? ((this[CONTEXT] < 0 ? null : native.fragDataLocation!(this[CONTEXT], id, String(name))) as number) : -1
  }
  clearBufferfv(buffer: number, drawbuffer: number, values: Uniform, srcOffset = 0): void {
    const v = typed(Float32Array, values, srcOffset)
    contextHooks.request?.()
    if (this[CONTEXT] >= 0) native.clearBuffer!(this[CONTEXT], buffer, drawbuffer, 0, new Uint8Array(v.buffer, v.byteOffset, 16), v[0] ?? 0, 0)
  }
  clearBufferiv(buffer: number, drawbuffer: number, values: Uniform, srcOffset = 0): void {
    const v = typed(Int32Array, values, srcOffset)
    contextHooks.request?.()
    if (this[CONTEXT] >= 0) native.clearBuffer!(this[CONTEXT], buffer, drawbuffer, 1, new Uint8Array(v.buffer, v.byteOffset, 16), 0, v[0] ?? 0)
  }
  clearBufferuiv(buffer: number, drawbuffer: number, values: Uniform, srcOffset = 0): void {
    const v = typed(Uint32Array, values, srcOffset)
    contextHooks.request?.()
    if (this[CONTEXT] >= 0) native.clearBuffer!(this[CONTEXT], buffer, drawbuffer, 2, new Uint8Array(v.buffer, v.byteOffset, 16), 0, 0)
  }
  clearBufferfi(buffer: number, drawbuffer: number, depth: number, stencil: number): void {
    contextHooks.request?.()
    if (this[CONTEXT] >= 0) native.clearBuffer!(this[CONTEXT], buffer, drawbuffer, 0, new Uint8Array(16), depth, stencil)
  }
  drawRangeElements(mode: number, _start: number, _end: number, count: number, type: number, offset: number): void {
    this.drawElements(mode, count, type, offset)
  }

  createQuery(): WebGLQuery | null {
    return webglHooks.wrap(this, WebGLQuery, (this[CONTEXT] < 0 ? null : native.createQuery!(this[CONTEXT])))
  }
  deleteQuery(query: WebGLQuery | null): void {
    const id = this.#id(query, WebGLQuery)
    if (id && query && !query.deleted) {
      query.deleted = true
      if (this[CONTEXT] >= 0) native.deleteQuery!(this[CONTEXT], id)
    }
  }
  isQuery(query: WebGLQuery | null): boolean {
    return query instanceof WebGLQuery && !query.deleted && query.target !== 0
  }
  beginQuery(target: number, query: WebGLQuery): void {
    const id = this.#id(query, WebGLQuery)
    if (!id) return void this.#error(C.INVALID_OPERATION)
    if (this[CONTEXT] >= 0) native.beginQuery!(this[CONTEXT], target, id)
    query.target = target
    query.ended = -2
    this.#queries.add(query)
    this.#current.set(target, query)
  }
  endQuery(target: number): void {
    if (this[CONTEXT] >= 0) native.endQuery!(this[CONTEXT], target)
    for (const q of this.#queries) if (q.target === target && q.ended === -2) q.ended = epoch
    this.#current.delete(target)
  }
  #queries = new Set<WebGLQuery>()
  #current = new Map<number, WebGLQuery>()
  getQuery(target: number, name: number): WebGLQuery | null {
    if (name !== C.CURRENT_QUERY) {
      this.#error(C.INVALID_ENUM)
      return null
    }
    return this.#current.get(target) ?? null
  }
  getQueryParameter(query: WebGLQuery, name: number): unknown {
    const id = this.#id(query, WebGLQuery)
    if (!id) return null
    if (query.ended === epoch) {
      if (name === C.QUERY_RESULT_AVAILABLE) return false
      if (name === C.QUERY_RESULT) return 0
    }
    const v = (this[CONTEXT] < 0 ? null : native.queryResult!(this[CONTEXT], id, name))
    if (v == null) return null
    if (name === C.QUERY_RESULT_AVAILABLE) return !!v
    return query.target === C.ANY_SAMPLES_PASSED || query.target === C.ANY_SAMPLES_PASSED_CONSERVATIVE ? !!v : v
  }

  createSampler(): WebGLSampler | null {
    return webglHooks.wrap(this, WebGLSampler, (this[CONTEXT] < 0 ? null : native.createSampler!(this[CONTEXT])))
  }
  deleteSampler(sampler: WebGLSampler | null): void {
    const id = this.#id(sampler, WebGLSampler)
    if (id && sampler && !sampler.deleted) {
      sampler.deleted = true
      if (this[CONTEXT] >= 0) native.deleteSampler!(this[CONTEXT], id)
    }
  }
  isSampler(sampler: WebGLSampler | null): boolean {
    return sampler instanceof WebGLSampler && !sampler.deleted
  }
  bindSampler(unit: number, sampler: WebGLSampler | null): void {
    const id = this.#id(sampler, WebGLSampler)
    if (id !== undefined) (this[CONTEXT] < 0 ? null : native.bindSampler!(this[CONTEXT], unit, id))
  }
  samplerParameteri(sampler: WebGLSampler, name: number, value: number): void {
    const id = this.#id(sampler, WebGLSampler)
    if (id) (this[CONTEXT] < 0 ? null : native.samplerParameter!(this[CONTEXT], id, name, value))
  }
  samplerParameterf(sampler: WebGLSampler, name: number, value: number): void {
    const id = this.#id(sampler, WebGLSampler)
    if (id) (this[CONTEXT] < 0 ? null : native.samplerParameter!(this[CONTEXT], id, name, value))
  }
  getSamplerParameter(sampler: WebGLSampler, name: number): unknown {
    const id = this.#id(sampler, WebGLSampler)
    return id ? (this[CONTEXT] < 0 ? null : native.getSamplerParameter!(this[CONTEXT], id, name)) : null
  }

  fenceSync(condition: number, flags: number): WebGLSync | null {
    if (condition !== C.SYNC_GPU_COMMANDS_COMPLETE || flags !== 0) {
      this.#error(condition !== C.SYNC_GPU_COMMANDS_COMPLETE ? C.INVALID_ENUM : C.INVALID_VALUE)
      return null
    }
    const sync = webglHooks.wrap(this, WebGLSync, (this[CONTEXT] < 0 ? null : native.fenceSync!(this[CONTEXT])))
    if (sync) sync.created = epoch
    return sync
  }
  isSync(sync: WebGLSync | null): boolean {
    return sync instanceof WebGLSync && !sync.deleted
  }
  deleteSync(sync: WebGLSync | null): void {
    const id = this.#id(sync, WebGLSync)
    if (id && sync) {
      sync.deleted = true
      if (this[CONTEXT] >= 0) native.deleteSync!(this[CONTEXT], id)
    }
  }
  clientWaitSync(sync: WebGLSync, _flags: number, _timeout: number): number {
    const id = this.#id(sync, WebGLSync)
    if (!id) return C.WAIT_FAILED
    if (sync.created === epoch) return C.TIMEOUT_EXPIRED
    return (this[CONTEXT] < 0 ? null : native.syncStatus!(this[CONTEXT], id)) ? C.CONDITION_SATISFIED : C.TIMEOUT_EXPIRED
  }
  waitSync(_sync: WebGLSync, _flags: number, _timeout: number): void {}
  getSyncParameter(sync: WebGLSync, name: number): unknown {
    const id = this.#id(sync, WebGLSync)
    if (!id) return null
    switch (name) {
      case C.OBJECT_TYPE:
        return C.SYNC_FENCE
      case C.SYNC_STATUS:
        return sync.created !== epoch && (this[CONTEXT] < 0 ? null : native.syncStatus!(this[CONTEXT], id)) ? C.SIGNALED : C.UNSIGNALED
      case C.SYNC_CONDITION:
        return C.SYNC_GPU_COMMANDS_COMPLETE
      case C.SYNC_FLAGS:
        return 0
    }
    this.#error(C.INVALID_ENUM)
    return null
  }

  createTransformFeedback(): WebGLTransformFeedback | null {
    return webglHooks.wrap(this, WebGLTransformFeedback, (this[CONTEXT] < 0 ? null : native.createTransformFeedback!(this[CONTEXT])))
  }
  deleteTransformFeedback(tf: WebGLTransformFeedback | null): void {
    const id = this.#id(tf, WebGLTransformFeedback)
    if (id && tf) {
      tf.deleted = true
      if (this[CONTEXT] >= 0) native.deleteTransformFeedback!(this[CONTEXT], id)
    }
  }
  isTransformFeedback(tf: WebGLTransformFeedback | null): boolean {
    return tf instanceof WebGLTransformFeedback && !tf.deleted
  }
  bindTransformFeedback(_target: number, tf: WebGLTransformFeedback | null): void {
    const id = this.#id(tf, WebGLTransformFeedback)
    if (id !== undefined) (this[CONTEXT] < 0 ? null : native.bindTransformFeedback!(this[CONTEXT], id))
  }
  beginTransformFeedback(_mode: number): void {
    if (this[CONTEXT] >= 0) native.beginTransformFeedback!(this[CONTEXT])
  }
  endTransformFeedback(): void {
    this.#error(C.INVALID_OPERATION)
  }
  pauseTransformFeedback(): void {
    this.#error(C.INVALID_OPERATION)
  }
  resumeTransformFeedback(): void {
    this.#error(C.INVALID_OPERATION)
  }
  transformFeedbackVaryings(program: WebGLProgram, varyings: Iterable<string>, mode: number): void {
    const id = this.#id(program, WebGLProgram)
    if (!id) return
    program.varyings = Array.from(varyings, String)
    program.bufferMode = mode
    if (this[CONTEXT] >= 0) native.transformFeedbackVaryings!(this[CONTEXT], id, program.varyings, mode)
  }
  getTransformFeedbackVarying(_program: WebGLProgram, _index: number): WebGLActiveInfo | null {
    this.#error(C.INVALID_VALUE)
    return null
  }

  getUniformBlockIndex(program: WebGLProgram, name: string): number {
    const id = this.#id(program, WebGLProgram)
    return id ? ((this[CONTEXT] < 0 ? null : native.uniformBlockIndex!(this[CONTEXT], id, String(name))) as number) : C.INVALID_INDEX
  }
  uniformBlockBinding(program: WebGLProgram, index: number, binding: number): void {
    const id = this.#id(program, WebGLProgram)
    if (id) (this[CONTEXT] < 0 ? null : native.uniformBlockBinding!(this[CONTEXT], id, index, binding))
  }
  getActiveUniformBlockName(program: WebGLProgram, index: number): string | null {
    const id = this.#id(program, WebGLProgram)
    const info = id ? ((this[CONTEXT] < 0 ? null : native.blockInfo!(this[CONTEXT], id, index)) as { name: string } | null) : null
    if (!info) this.#error(C.INVALID_VALUE)
    return info?.name ?? null
  }
  getActiveUniformBlockParameter(program: WebGLProgram, index: number, name: number): unknown {
    const id = this.#id(program, WebGLProgram)
    type Block = { size: number; binding: number; count: number; indices: Uint32Array; vertex: boolean; fragment: boolean }
    const info = id ? ((this[CONTEXT] < 0 ? null : native.blockInfo!(this[CONTEXT], id, index)) as Block | null) : null
    if (!info) {
      this.#error(C.INVALID_VALUE)
      return null
    }
    switch (name) {
      case C.UNIFORM_BLOCK_BINDING:
        return info.binding
      case C.UNIFORM_BLOCK_DATA_SIZE:
        return info.size
      case C.UNIFORM_BLOCK_ACTIVE_UNIFORMS:
        return info.count
      case C.UNIFORM_BLOCK_ACTIVE_UNIFORM_INDICES:
        return info.indices
      case C.UNIFORM_BLOCK_REFERENCED_BY_VERTEX_SHADER:
        return info.vertex
      case C.UNIFORM_BLOCK_REFERENCED_BY_FRAGMENT_SHADER:
        return info.fragment
    }
    this.#error(C.INVALID_ENUM)
    return null
  }
  getUniformIndices(program: WebGLProgram, names: Iterable<string>): number[] | null {
    const id = this.#id(program, WebGLProgram)
    return id ? ((this[CONTEXT] < 0 ? null : native.uniformIndices!(this[CONTEXT], id, Array.from(names, String))) as number[] | null) : null
  }
  getActiveUniforms(program: WebGLProgram, indices: Iterable<number>, name: number): unknown[] | null {
    const id = this.#id(program, WebGLProgram)
    if (!id) return null
    const field: Record<number, string> = {
      [C.UNIFORM_TYPE]: 'type',
      [C.UNIFORM_SIZE]: 'size',
      [C.UNIFORM_BLOCK_INDEX]: 'block',
      [C.UNIFORM_OFFSET]: 'offset',
      [C.UNIFORM_ARRAY_STRIDE]: 'arrayStride',
      [C.UNIFORM_MATRIX_STRIDE]: 'matrixStride',
    }
    if (name === C.UNIFORM_IS_ROW_MAJOR) return Array.from(indices, () => false)
    const key = field[name]
    if (!key) {
      this.#error(C.INVALID_ENUM)
      return null
    }
    const out: unknown[] = []
    for (const i of indices) {
      const m = (this[CONTEXT] < 0 ? null : native.blockMember!(this[CONTEXT], id, i)) as Record<string, number> | null
      if (!m) {
        this.#error(C.INVALID_VALUE)
        return null
      }
      out.push(m[key])
    }
    return out
  }

  createVertexArray(): WebGLVertexArrayObject | null {
    return webglVertexArrays.create(this, WebGLVertexArrayObject)
  }
  deleteVertexArray(vao: WebGLVertexArrayObject | null): void {
    webglVertexArrays.delete(this, vao)
  }
  isVertexArray(vao: WebGLVertexArrayObject | null): boolean {
    return webglVertexArrays.is(this, vao)
  }
  bindVertexArray(vao: WebGLVertexArrayObject | null): void {
    webglVertexArrays.bind(this, vao)
  }
  drawArraysInstanced(mode: number, first: number, count: number, instances: number): void {
    webglHooks.draw(this, mode, first, count, instances, 0, 0)
  }
  drawElementsInstanced(mode: number, count: number, type: number, offset: number, instances: number): void {
    if (!type) return void this.#error(C.INVALID_ENUM)
    webglHooks.draw(this, mode, 0, count, instances, type, offset)
  }
  vertexAttribIPointer(index: number, size: number, type: number, stride: number, offset: number): void {
    if (this[CONTEXT] >= 0) native.vertexAttribPointer!(this[CONTEXT], index, size, type, false, stride, offset, true)
  }
  vertexAttribDivisor(index: number, divisor: number): void {
    if (this[CONTEXT] >= 0) native.vertexAttribDivisor!(this[CONTEXT], index, divisor)
  }
  vertexAttribI4i(i: number, x: number, y: number, z: number, w: number): void {
    if (this[CONTEXT] >= 0) native.vertexAttrib!(this[CONTEXT], i, 1, x, y, z, w)
  }
  vertexAttribI4ui(i: number, x: number, y: number, z: number, w: number): void {
    if (this[CONTEXT] >= 0) native.vertexAttrib!(this[CONTEXT], i, 2, x, y, z, w)
  }
  vertexAttribI4iv(i: number, v: ArrayLike<number>): void {
    if (this[CONTEXT] >= 0) native.vertexAttrib!(this[CONTEXT], i, 1, v[0], v[1], v[2], v[3])
  }
  vertexAttribI4uiv(i: number, v: ArrayLike<number>): void {
    if (this[CONTEXT] >= 0) native.vertexAttrib!(this[CONTEXT], i, 2, v[0], v[1], v[2], v[3])
  }

  vertexAttribDivisorANGLE(index: number, divisor: number): void {
    this.vertexAttribDivisor(index, divisor)
  }
}
constants(WebGL2RenderingContext, { ...WEBGL1, ...WEBGL2 })
tag(WebGL2RenderingContext)

const proto = (Kind: typeof WebGLContextBase) => Kind.prototype as unknown as Record<string, unknown>
for (const [suffix, kind, Kind] of [['f', 0, Float32Array], ['i', 1, Int32Array], ['ui', 2, Uint32Array]] as const) {
  const on = proto(suffix === 'ui' ? WebGL2RenderingContext : WebGLContextBase)
  for (let n = 1; n <= 4; n++) {
    on[`uniform${n}${suffix}`] = function (this: WebGLContextBase, location: WebGLUniformLocation | null, ...values: number[]) {
      this._uniform(location, kind, n, 0, false, new Kind(values.slice(0, n)))
    }
    on[`uniform${n}${suffix}v`] = function (this: WebGLContextBase, location: WebGLUniformLocation | null, data: Uniform, srcOffset = 0, srcLength = 0) {
      this._uniform(location, kind, n, 0, false, typed(Kind as never, data, srcOffset, srcLength))
    }
  }
}
for (const [c, r] of [[2, 2], [3, 3], [4, 4], [2, 3], [2, 4], [3, 2], [3, 4], [4, 2], [4, 3]] as const) {
  const name = c === r ? `uniformMatrix${c}fv` : `uniformMatrix${c}x${r}fv`
  proto(c === r ? WebGLContextBase : WebGL2RenderingContext)[name] = function (
    this: WebGLContextBase, location: WebGLUniformLocation | null, transpose: boolean, data: Uniform, srcOffset = 0, srcLength = 0,
  ) {
    this._uniform(location, 3, c, r, !!transpose, typed(Float32Array, data, srcOffset, srcLength))
  }
}
