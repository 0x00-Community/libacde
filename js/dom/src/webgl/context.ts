import { fire, type EventTarget } from '../core/event'
import { DOMException } from '../core/exception'
import { constants, tag } from '../core/host'
import { WEBGL1 } from './constants'
import { webglExtension as extension } from './extensions'
import {
  WebGLActiveInfo, WebGLBuffer, WebGLContextEvent, WebGLFramebuffer, WebGLObject, WebGLProgram, WebGLRenderbuffer, WebGLShader, WebGLShaderPrecisionFormat,
  WebGLTexture, WebGLUniformLocation, WebGLVertexArrayObject, WebGLVertexArrayObjectOES,
} from './objects'
import {
  type Base, type CanvasLike, contextHooks, isWebglSampler as isSampler, type View, webglBytes as bytesOf, webglContextId as CONTEXT,
  webglContextNodes as contextNodes, webglEnums as C, webglGeneration as GENERATION, webglHooks, webglNative as native, webglObjectId as OBJECT,
  webglOwner as OWNER, webglSource as sourceOf, webglToken as TOKEN,
} from './shared'

export class WebGLContextBase {
  readonly canvas: CanvasLike
  #c: number
  #webgl2: boolean
  #lost = false
  #restorable = false
  #generation = 0
  #drawn = false
  #attributes: Record<string, unknown>
  #objects = new Map<number, WebGLObject>()
  #extensions = new Map<string, object>()
  #program: WebGLProgram | null = null

  constructor(token: symbol, canvas: CanvasLike, context: number, webgl2: boolean, attributes: Record<string, unknown>) {
    if (token !== TOKEN) throw new TypeError('Illegal constructor')
    this.canvas = canvas
    this.#c = context
    this.#webgl2 = webgl2
    this.#attributes = attributes
  }

  static {
    contextHooks.present = (gl) => {
      if (gl.#lost || !gl.#drawn) return false
      gl.#drawn = false
      return native.present(gl.#c)
    }
    contextHooks.drawn = (gl) => gl.#drawn
    contextHooks.pixels = (gl) => (gl.#lost ? null : native.pixels(gl.#c))
    contextHooks.png = (gl) => (gl.#lost ? null : (native.png(gl.#c)?.rgba ?? null))
    contextHooks.resize = (gl) => {
      if (gl.#lost) return
      native.resize(gl.#c, gl.canvas.width, gl.canvas.height)
      gl.#drawn = true
    }
    contextHooks.lose = (gl) => {
      if (gl.#lost) return
      gl.#lost = true
      const event = new WebGLContextEvent('webglcontextlost', { cancelable: true, statusMessage: '' })
      fire(gl.canvas as unknown as EventTarget, event)
      gl.#restorable = event.defaultPrevented
    }
    contextHooks.restore = (gl) => {
      if (!gl.#lost || !gl.#restorable) return
      const node = contextNodes.get(gl)
      if (node === undefined) return
      const id = native.create(node, gl.#webgl2, gl.#attributes, Math.max(1, gl.canvas.width), Math.max(1, gl.canvas.height))
      if (id == null) return
      native.release(gl.#c)
      gl.#c = id
      gl.#generation++
      gl.#objects.clear()
      gl.#extensions.clear()
      gl.#program = null
      gl.#lost = false
      gl.#restorable = false
      gl.#drawn = true
      fire(gl.canvas as unknown as EventTarget, new WebGLContextEvent('webglcontextrestored', { cancelable: false, statusMessage: '' }))
    }
    contextHooks.id = (gl) => gl.#c
  }

  #id<T extends WebGLObject>(object: T | null | undefined, Kind: abstract new (...args: never[]) => T): number | undefined {
    if (object == null) return 0
    if (!(object instanceof Kind)) throw new TypeError(`expected ${Kind.name}`)
    if (object[OWNER] !== this || object[GENERATION] !== this.#generation) {
      native.error(this.#c, C.INVALID_OPERATION)
      return undefined
    }
    return object[OBJECT]
  }

  #wrap<T extends WebGLObject>(Kind: new (token: symbol, owner: Base, id: number) => T, id: number | null): T | null {
    if (!id) return null
    const object = new Kind(TOKEN, this, id)
    object[GENERATION] = this.#generation
    this.#objects.set(id, object)
    return object
  }

  #object(value: unknown): unknown {
    if (value && typeof value === 'object' && 'kind' in value && 'id' in value) return this.#objects.get((value as { id: number }).id) ?? null
    return value
  }

  get [CONTEXT](): number {
    return this.#lost ? -1 : this.#c
  }

  get drawingBufferWidth(): number {
    return this.#lost ? 0 : (((this.#lost ? null : native.drawingSize!(this.#c)) as number[])[0] ?? 0)
  }
  get drawingBufferHeight(): number {
    return this.#lost ? 0 : (((this.#lost ? null : native.drawingSize!(this.#c)) as number[])[1] ?? 0)
  }
  get drawingBufferColorSpace(): string {
    return 'srgb'
  }
  set drawingBufferColorSpace(_: string) {}
  get unpackColorSpace(): string {
    return 'srgb'
  }
  set unpackColorSpace(_: string) {}
  drawingBufferStorage(): void {
    throw new DOMException('drawingBufferStorage is not supported', 'NotSupportedError')
  }

  getContextAttributes(): Record<string, unknown> | null {
    return this.#lost ? null : { ...this.#attributes }
  }
  isContextLost(): boolean {
    return this.#lost
  }
  makeXRCompatible(): Promise<void> {
    return Promise.reject(new DOMException('WebXR is not supported', 'InvalidStateError'))
  }

  getSupportedExtensions(): string[] | null {
    return this.#lost ? null : ((this.#lost ? null : native.supported!(this.#c)) as string[])
  }

  getExtension(name: string): object | null {
    if (this.#lost) return null
    const supported = this.getSupportedExtensions() ?? []
    const found = supported.find((n) => n.toLowerCase() === String(name).toLowerCase())
    if (!found) return null
    let ext = this.#extensions.get(found)
    if (!ext) {
      if (!this.#lost) native.enableExtension!(this.#c, found)
      ext = extension(this, found)
      this.#extensions.set(found, ext)
    }
    return ext
  }

  getError(): number {
    if (this.#lost) return C.CONTEXT_LOST_WEBGL
    return (this.#lost ? null : native.getError!(this.#c)) as number
  }

  activeTexture(texture: number): void {
    if (!this.#lost) native.activeTexture!(this.#c, texture)
  }
  blendColor(r: number, g: number, b: number, a: number): void {
    if (!this.#lost) native.blendColor!(this.#c, r, g, b, a)
  }
  blendEquation(mode: number): void {
    if (!this.#lost) native.blendEquation!(this.#c, mode, mode)
  }
  blendEquationSeparate(rgb: number, alpha: number): void {
    if (!this.#lost) native.blendEquation!(this.#c, rgb, alpha)
  }
  blendFunc(src: number, dst: number): void {
    if (!this.#lost) native.blendFunc!(this.#c, src, dst, src, dst)
  }
  blendFuncSeparate(srcRgb: number, dstRgb: number, srcAlpha: number, dstAlpha: number): void {
    if (!this.#lost) native.blendFunc!(this.#c, srcRgb, dstRgb, srcAlpha, dstAlpha)
  }
  clearColor(r: number, g: number, b: number, a: number): void {
    if (!this.#lost) native.clearColor!(this.#c, r, g, b, a)
  }
  clearDepth(d: number): void {
    if (!this.#lost) native.clearDepth!(this.#c, d)
  }
  clearStencil(s: number): void {
    if (!this.#lost) native.clearStencil!(this.#c, s)
  }
  colorMask(r: boolean, g: boolean, b: boolean, a: boolean): void {
    if (!this.#lost) native.colorMask!(this.#c, !!r, !!g, !!b, !!a)
  }
  cullFace(mode: number): void {
    if (!this.#lost) native.cullFace!(this.#c, mode)
  }
  depthFunc(f: number): void {
    if (!this.#lost) native.depthFunc!(this.#c, f)
  }
  depthMask(on: boolean): void {
    if (!this.#lost) native.depthMask!(this.#c, !!on)
  }
  depthRange(near: number, far: number): void {
    if (!this.#lost) native.depthRange!(this.#c, near, far)
  }
  disable(cap: number): void {
    if (!this.#lost) native.enable!(this.#c, cap, false)
  }
  enable(cap: number): void {
    if (!this.#lost) native.enable!(this.#c, cap, true)
  }
  isEnabled(cap: number): boolean {
    return !!(this.#lost ? null : native.isEnabled!(this.#c, cap))
  }
  frontFace(mode: number): void {
    if (!this.#lost) native.frontFace!(this.#c, mode)
  }
  hint(target: number, mode: number): void {
    if (!this.#lost) native.hint!(this.#c, target, mode)
  }
  lineWidth(w: number): void {
    if (!this.#lost) native.lineWidth!(this.#c, w)
  }
  pixelStorei(name: number, value: number | boolean): void {
    if (!this.#lost) native.pixelStorei!(this.#c, name, Number(value))
  }
  polygonOffset(factor: number, units: number): void {
    if (!this.#lost) native.polygonOffset!(this.#c, factor, units)
  }
  sampleCoverage(value: number, invert: boolean): void {
    if (!this.#lost) native.sampleCoverage!(this.#c, value, !!invert)
  }
  scissor(x: number, y: number, w: number, h: number): void {
    if (!this.#lost) native.scissor!(this.#c, x, y, w, h)
  }
  viewport(x: number, y: number, w: number, h: number): void {
    if (!this.#lost) native.viewport!(this.#c, x, y, w, h)
  }
  stencilFunc(func: number, ref: number, mask: number): void {
    if (!this.#lost) native.stencilFunc!(this.#c, C.FRONT_AND_BACK, func, ref, mask >>> 0)
  }
  stencilFuncSeparate(face: number, func: number, ref: number, mask: number): void {
    if (!this.#lost) native.stencilFunc!(this.#c, face, func, ref, mask >>> 0)
  }
  stencilMask(mask: number): void {
    if (!this.#lost) native.stencilMask!(this.#c, C.FRONT_AND_BACK, mask >>> 0)
  }
  stencilMaskSeparate(face: number, mask: number): void {
    if (!this.#lost) native.stencilMask!(this.#c, face, mask >>> 0)
  }
  stencilOp(fail: number, zfail: number, zpass: number): void {
    if (!this.#lost) native.stencilOp!(this.#c, C.FRONT_AND_BACK, fail, zfail, zpass)
  }
  stencilOpSeparate(face: number, fail: number, zfail: number, zpass: number): void {
    if (!this.#lost) native.stencilOp!(this.#c, face, fail, zfail, zpass)
  }

  flush(): void {
    if (!this.#lost) native.flush!(this.#c)
  }
  finish(): void {
    if (!this.#lost) native.flush!(this.#c)
  }

  createBuffer(): WebGLBuffer | null {
    return this.#wrap(WebGLBuffer, (this.#lost ? null : native.createBuffer!(this.#c)))
  }
  deleteBuffer(buffer: WebGLBuffer | null): void {
    const id = this.#id(buffer, WebGLBuffer)
    if (!id || !buffer || buffer.deleted) return
    buffer.deleted = true
    if (!this.#lost) native.deleteBuffer!(this.#c, id)
  }
  isBuffer(buffer: WebGLBuffer | null): boolean {
    return buffer instanceof WebGLBuffer && buffer[OWNER] === this && !buffer.deleted && !!(this.#lost ? null : native.exists!(this.#c, buffer[OBJECT]))
  }
  bindBuffer(target: number, buffer: WebGLBuffer | null): void {
    const id = this.#id(buffer, WebGLBuffer)
    if (id === undefined) return
    if (buffer?.deleted) return void native.error(this.#c, C.INVALID_OPERATION)
    if (!this.#lost) native.bindBuffer!(this.#c, target, id)
  }
  bufferData(target: number, data: number | View | null, usage: number, srcOffset = 0, length = 0): void {
    if (typeof data === 'number') {
      if (data < 0) return void native.error(this.#c, C.INVALID_VALUE)
      return void (this.#lost ? null : native.bufferData!(this.#c, target, null, data, usage))
    }
    if (data == null) return void native.error(this.#c, C.INVALID_VALUE)
    const bytes = bytesOf(data, srcOffset, length)
    if (!bytes) return void native.error(this.#c, C.INVALID_VALUE)
    if (!this.#lost) native.bufferData!(this.#c, target, bytes, bytes.byteLength, usage)
  }
  bufferSubData(target: number, offset: number, data: View, srcOffset = 0, length = 0): void {
    const bytes = bytesOf(data, srcOffset, length)
    if (!bytes) return void native.error(this.#c, C.INVALID_VALUE)
    if (!this.#lost) native.bufferSubData!(this.#c, target, offset, bytes)
  }
  getBufferParameter(target: number, name: number): unknown {
    return (this.#lost ? null : native.bufferParameter!(this.#c, target, name))
  }

  createTexture(): WebGLTexture | null {
    return this.#wrap(WebGLTexture, (this.#lost ? null : native.createTexture!(this.#c)))
  }
  deleteTexture(texture: WebGLTexture | null): void {
    const id = this.#id(texture, WebGLTexture)
    if (!id || !texture || texture.deleted) return
    texture.deleted = true
    if (!this.#lost) native.deleteTexture!(this.#c, id)
  }
  isTexture(texture: WebGLTexture | null): boolean {
    return texture instanceof WebGLTexture && texture[OWNER] === this && !texture.deleted && !!(this.#lost ? null : native.exists!(this.#c, texture[OBJECT]))
  }
  bindTexture(target: number, texture: WebGLTexture | null): void {
    const id = this.#id(texture, WebGLTexture)
    if (id === undefined) return
    if (texture?.deleted) return void native.error(this.#c, C.INVALID_OPERATION)
    if (!this.#lost) native.bindTexture!(this.#c, target, id)
  }
  texParameterf(target: number, name: number, value: number): void {
    if (!this.#lost) native.texParameter!(this.#c, target, name, value)
  }
  texParameteri(target: number, name: number, value: number): void {
    if (!this.#lost) native.texParameter!(this.#c, target, name, value)
  }
  getTexParameter(target: number, name: number): unknown {
    const v = (this.#lost ? null : native.getTexParameter!(this.#c, target, name))
    if (v === null) return null
    if (name === C.TEXTURE_IMMUTABLE_FORMAT) return !!v
    return v
  }
  generateMipmap(target: number): void {
    if (!this.#lost) native.generateMipmap!(this.#c, target)
  }

  texImage2D(target: number, level: number, internal: number, ...rest: unknown[]): void {
    if (rest.length === 3) {
      const [format, type, source] = rest as [number, number, unknown]
      return void this.#source(target, level, internal, format, type, source, null)
    }
    const [width, height, border, format, type, pixels, srcOffset] = rest as [number, number, number, number, number, unknown, number?]
    if (typeof pixels === 'number') return void native.error(this.#c, C.INVALID_OPERATION)
    if (pixels != null && !ArrayBuffer.isView(pixels)) return void this.#source(target, level, internal, format, type, pixels, null, [width, height])
    const bytes = pixels == null ? null : bytesOf(pixels as View, srcOffset ?? 0)
    if (!this.#lost) native.texImage!(this.#c, target, level, internal, width, height, 1, border, format, type, bytes)
  }
  texSubImage2D(target: number, level: number, x: number, y: number, ...rest: unknown[]): void {
    if (rest.length === 3) {
      const [format, type, source] = rest as [number, number, unknown]
      return void this.#source(target, level, 0, format, type, source, [x, y, 0])
    }
    const [width, height, format, type, pixels, srcOffset] = rest as [number, number, number, number, unknown, number?]
    if (typeof pixels === 'number') return void native.error(this.#c, C.INVALID_OPERATION)
    if (pixels != null && !ArrayBuffer.isView(pixels)) return void this.#source(target, level, 0, format, type, pixels, [x, y, 0], [width, height])
    if (pixels == null) throw new TypeError('texSubImage2D: pixels is null')
    if (!this.#lost) native.texSubImage!(this.#c, target, level, x, y, 0, width, height, 1, format, type, bytesOf(pixels as View, srcOffset ?? 0))
  }
  #source(target: number, level: number, internal: number, format: number, type: number, source: unknown, sub: number[] | null, _size?: number[]): void {
    const s = sourceOf(source)
    if (!s) throw new TypeError('texImage: not an image source')
    const [kind, a, b, data] = s
    const [x, y, z] = sub ?? [null, null, null]
    native.texImageSource(this.#c, target, level, internal, format, type, kind, a, b, data, x, y, z)
  }
  compressedTexImage2D(
    target: number, level: number, internal: number, width: number, height: number, border: number, data: View, srcOffset = 0, length = 0,
  ): void {
    if (border !== 0) return void native.error(this.#c, C.INVALID_VALUE)
    if (!this.#lost) native.compressedTexImage!(this.#c, target, level, internal, width, height, 1, bytesOf(data, srcOffset, length), null)
  }
  compressedTexSubImage2D(
    target: number, level: number, x: number, y: number, width: number, height: number, format: number, data: View, srcOffset = 0, length = 0,
  ): void {
    if (!this.#lost) native.compressedTexImage!(this.#c, target, level, format, width, height, 1, bytesOf(data, srcOffset, length), x, y, 0)
  }
  copyTexImage2D(target: number, level: number, internal: number, x: number, y: number, width: number, height: number, border: number): void {
    if (border !== 0) return void native.error(this.#c, C.INVALID_VALUE)
    if (!this.#lost) native.copyTexImage!(this.#c, target, level, internal || C.RGBA, 0, 0, 0, x, y, width, height)
  }
  copyTexSubImage2D(target: number, level: number, xoffset: number, yoffset: number, x: number, y: number, width: number, height: number): void {
    if (!this.#lost) native.copyTexImage!(this.#c, target, level, 0, xoffset, yoffset, 0, x, y, width, height)
  }

  createFramebuffer(): WebGLFramebuffer | null {
    return this.#wrap(WebGLFramebuffer, (this.#lost ? null : native.createFramebuffer!(this.#c)))
  }
  deleteFramebuffer(fb: WebGLFramebuffer | null): void {
    const id = this.#id(fb, WebGLFramebuffer)
    if (!id || !fb || fb.deleted) return
    fb.deleted = true
    if (!this.#lost) native.deleteFramebuffer!(this.#c, id)
  }
  isFramebuffer(fb: WebGLFramebuffer | null): boolean {
    return fb instanceof WebGLFramebuffer && fb[OWNER] === this && !fb.deleted && !!(this.#lost ? null : native.exists!(this.#c, fb[OBJECT]))
  }
  bindFramebuffer(target: number, fb: WebGLFramebuffer | null): void {
    const id = this.#id(fb, WebGLFramebuffer)
    if (id === undefined) return
    if (fb?.deleted) return void native.error(this.#c, C.INVALID_OPERATION)
    if (!this.#lost) native.bindFramebuffer!(this.#c, target, id)
  }
  createRenderbuffer(): WebGLRenderbuffer | null {
    return this.#wrap(WebGLRenderbuffer, (this.#lost ? null : native.createRenderbuffer!(this.#c)))
  }
  deleteRenderbuffer(rb: WebGLRenderbuffer | null): void {
    const id = this.#id(rb, WebGLRenderbuffer)
    if (!id || !rb || rb.deleted) return
    rb.deleted = true
    if (!this.#lost) native.deleteRenderbuffer!(this.#c, id)
  }
  isRenderbuffer(rb: WebGLRenderbuffer | null): boolean {
    return rb instanceof WebGLRenderbuffer && rb[OWNER] === this && !rb.deleted && !!(this.#lost ? null : native.exists!(this.#c, rb[OBJECT]))
  }
  bindRenderbuffer(target: number, rb: WebGLRenderbuffer | null): void {
    const id = this.#id(rb, WebGLRenderbuffer)
    if (id === undefined) return
    if (!this.#lost) native.bindRenderbuffer!(this.#c, target, id)
  }
  renderbufferStorage(target: number, internal: number, width: number, height: number): void {
    if (!this.#lost) native.renderbufferStorage!(this.#c, target, 0, internal, width, height)
  }
  getRenderbufferParameter(target: number, name: number): unknown {
    return (this.#lost ? null : native.renderbufferParameter!(this.#c, target, name))
  }
  framebufferRenderbuffer(target: number, attachment: number, rbtarget: number, rb: WebGLRenderbuffer | null): void {
    const id = this.#id(rb, WebGLRenderbuffer)
    if (id === undefined) return
    if (!this.#lost) native.framebufferRenderbuffer!(this.#c, target, attachment, rbtarget, id)
  }
  framebufferTexture2D(target: number, attachment: number, textarget: number, texture: WebGLTexture | null, level: number): void {
    const id = this.#id(texture, WebGLTexture)
    if (id === undefined) return
    if (!this.#lost) native.framebufferTexture!(this.#c, target, attachment, textarget, id, level, 0)
  }
  checkFramebufferStatus(target: number): number {
    return this.#lost ? 0 : ((this.#lost ? null : native.checkFramebufferStatus!(this.#c, target)) as number)
  }
  getFramebufferAttachmentParameter(target: number, attachment: number, name: number): unknown {
    return this.#object((this.#lost ? null : native.attachmentParameter!(this.#c, target, attachment, name)))
  }

  createShader(type: number): WebGLShader | null {
    const shader = this.#wrap(WebGLShader, (this.#lost ? null : native.createShader!(this.#c, type)))
    if (shader) this.#shaderTypes.set(shader[OBJECT], type)
    return shader
  }
  deleteShader(shader: WebGLShader | null): void {
    const id = this.#id(shader, WebGLShader)
    if (!id || !shader || shader.deleted) return
    shader.deleted = true
    if (!this.#lost) native.deleteShader!(this.#c, id)
  }
  isShader(shader: WebGLShader | null): boolean {
    if (!(shader instanceof WebGLShader) || shader[OWNER] !== this || (shader.deleted && shader.attached === 0)) return false
    return !!(this.#lost ? null : native.exists!(this.#c, shader[OBJECT]))
  }
  shaderSource(shader: WebGLShader, source: string): void {
    const id = this.#id(shader, WebGLShader)
    if (id) (this.#lost ? null : native.shaderSource!(this.#c, id, String(source)))
  }
  getShaderSource(shader: WebGLShader): string | null {
    const id = this.#id(shader, WebGLShader)
    return id ? ((this.#lost ? null : native.getShaderSource!(this.#c, id)) as string | null) : null
  }
  compileShader(shader: WebGLShader): void {
    const id = this.#id(shader, WebGLShader)
    if (!id) return
    if (!this.#lost) native.compileShader!(this.#c, id)
    shader.compiled = (this.#lost ? null : native.shaderInfoLog!(this.#c, id)) === ''
  }
  getShaderInfoLog(shader: WebGLShader): string | null {
    const id = this.#id(shader, WebGLShader)
    return id ? ((this.#lost ? null : native.shaderInfoLog!(this.#c, id)) as string | null) : null
  }
  getShaderParameter(shader: WebGLShader, name: number): unknown {
    const id = this.#id(shader, WebGLShader)
    if (!id) return null
    switch (name) {
      case C.SHADER_TYPE:
        return shader instanceof WebGLShader ? (this.#shaderTypes.get(id) ?? null) : null
      case C.DELETE_STATUS:
        return shader.deleted
      case C.COMPILE_STATUS:
        return shader.compiled
      case 0x91b1:
        return true
    }
    native.error(this.#c, C.INVALID_ENUM)
    return null
  }
  #shaderTypes = new Map<number, number>()
  getShaderPrecisionFormat(shaderType: number, precision: number): WebGLShaderPrecisionFormat | null {
    if (shaderType !== C.VERTEX_SHADER && shaderType !== C.FRAGMENT_SHADER) {
      native.error(this.#c, C.INVALID_ENUM)
      return null
    }
    switch (precision) {
      case C.LOW_FLOAT:
      case C.MEDIUM_FLOAT:
      case C.HIGH_FLOAT:
        return new WebGLShaderPrecisionFormat(TOKEN, 127, 127, 23)
      case C.LOW_INT:
      case C.MEDIUM_INT:
      case C.HIGH_INT:
        return new WebGLShaderPrecisionFormat(TOKEN, 31, 30, 0)
    }
    native.error(this.#c, C.INVALID_ENUM)
    return null
  }

  createProgram(): WebGLProgram | null {
    return this.#wrap(WebGLProgram, (this.#lost ? null : native.createProgram!(this.#c)))
  }
  deleteProgram(program: WebGLProgram | null): void {
    const id = this.#id(program, WebGLProgram)
    if (!id || !program || program.deleted) return
    program.deleted = true
    if (!this.#lost) native.deleteProgram!(this.#c, id)
  }
  isProgram(program: WebGLProgram | null): boolean {
    return program instanceof WebGLProgram && program[OWNER] === this && !!(this.#lost ? null : native.exists!(this.#c, program[OBJECT]))
  }
  attachShader(program: WebGLProgram, shader: WebGLShader): void {
    const p = this.#id(program, WebGLProgram)
    const s = this.#id(shader, WebGLShader)
    if (!p || !s) return
    if (!this.#lost) native.attachShader!(this.#c, p, s)
    shader.attached++
  }
  detachShader(program: WebGLProgram, shader: WebGLShader): void {
    const p = this.#id(program, WebGLProgram)
    const s = this.#id(shader, WebGLShader)
    if (!p || !s) return
    if (!this.#lost) native.detachShader!(this.#c, p, s)
    shader.attached = Math.max(0, shader.attached - 1)
  }
  getAttachedShaders(program: WebGLProgram): WebGLShader[] | null {
    const id = this.#id(program, WebGLProgram)
    if (!id) return null
    return ((this.#lost ? null : native.attachedShaders!(this.#c, id)) as number[]).map((s) => this.#objects.get(s) as WebGLShader)
  }
  bindAttribLocation(program: WebGLProgram, index: number, name: string): void {
    const id = this.#id(program, WebGLProgram)
    if (id) (this.#lost ? null : native.bindAttribLocation!(this.#c, id, index, String(name)))
  }
  linkProgram(program: WebGLProgram): void {
    const id = this.#id(program, WebGLProgram)
    if (!id) return
    if (!this.#lost) native.linkProgram!(this.#c, id)
    program.linked = (this.#lost ? null : native.programInfoLog!(this.#c, id)) === ''
    program.serial = (this.#lost ? null : native.programSerial!(this.#c, id)) as number
  }
  validateProgram(program: WebGLProgram): void {
    const id = this.#id(program, WebGLProgram)
    if (!id) return
    if (!this.#lost) native.validateProgram!(this.#c, id)
    program.validated = program.linked
  }
  getProgramInfoLog(program: WebGLProgram): string | null {
    const id = this.#id(program, WebGLProgram)
    return id ? ((this.#lost ? null : native.programInfoLog!(this.#c, id)) as string | null) : null
  }
  getProgramParameter(program: WebGLProgram, name: number): unknown {
    const id = this.#id(program, WebGLProgram)
    if (!id) return null
    switch (name) {
      case C.DELETE_STATUS:
        return program.deleted
      case C.LINK_STATUS:
        return program.linked
      case C.VALIDATE_STATUS:
        return program.validated
      case C.ATTACHED_SHADERS:
        return ((this.#lost ? null : native.attachedShaders!(this.#c, id)) as number[]).length
      case C.ACTIVE_ATTRIBUTES:
        return (this.#lost ? null : native.activeAttribCount!(this.#c, id))
      case C.ACTIVE_UNIFORMS:
        return (this.#lost ? null : native.activeUniformCount!(this.#c, id))
      case 0x91b1:
        return true
    }
    if (this.#webgl2) {
      switch (name) {
        case C.ACTIVE_UNIFORM_BLOCKS: {
          let n = 0
          while ((this.#lost ? null : native.blockInfo!(this.#c, id, n))) n++
          return n
        }
        case C.TRANSFORM_FEEDBACK_BUFFER_MODE:
          return program.bufferMode
        case C.TRANSFORM_FEEDBACK_VARYINGS:
          return program.varyings.length
      }
    }
    native.error(this.#c, C.INVALID_ENUM)
    return null
  }
  useProgram(program: WebGLProgram | null): void {
    const id = this.#id(program, WebGLProgram)
    if (id === undefined) return
    if (program?.deleted) return void native.error(this.#c, C.INVALID_OPERATION)
    if ((this.#lost ? null : native.useProgram!(this.#c, id))) this.#program = program
  }
  getAttribLocation(program: WebGLProgram, name: string): number {
    const id = this.#id(program, WebGLProgram)
    return id ? ((this.#lost ? null : native.attribLocation!(this.#c, id, String(name))) as number) : -1
  }
  getActiveAttrib(program: WebGLProgram, index: number): WebGLActiveInfo | null {
    const id = this.#id(program, WebGLProgram)
    const info = id ? ((this.#lost ? null : native.activeAttrib!(this.#c, id, index)) as { name: string; size: number; type: number } | null) : null
    return info && new WebGLActiveInfo(TOKEN, info.size, info.type, info.name)
  }
  getActiveUniform(program: WebGLProgram, index: number): WebGLActiveInfo | null {
    const id = this.#id(program, WebGLProgram)
    const info = id ? ((this.#lost ? null : native.activeUniform!(this.#c, id, index)) as { name: string; size: number; type: number } | null) : null
    return info && new WebGLActiveInfo(TOKEN, info.size, info.type, info.name)
  }
  getUniformLocation(program: WebGLProgram, name: string): WebGLUniformLocation | null {
    const id = this.#id(program, WebGLProgram)
    if (!id) return null
    const index = (this.#lost ? null : native.uniformLocation!(this.#c, id, String(name))) as number
    return index < 0 ? null : new WebGLUniformLocation(TOKEN, program, index, program.serial)
  }
  getUniform(program: WebGLProgram, location: WebGLUniformLocation): unknown {
    const id = this.#id(program, WebGLProgram)
    if (!id || !(location instanceof WebGLUniformLocation)) return null
    type Read = { type: number; value: ArrayLike<number> | boolean[] }
    const r = (this.#lost ? null : native.getUniform!(this.#c, id, location.index, location.serial)) as Read | null
    if (!r) return null
    const v = r.value
    const scalar = [C.FLOAT, C.INT, C.UNSIGNED_INT, C.BOOL].includes(r.type) || r.type >= C.SAMPLER_2D && r.type <= C.SAMPLER_CUBE || isSampler(r.type)
    return scalar ? (v as ArrayLike<number>)[0] : v
  }
  _uniform(location: WebGLUniformLocation | null, kind: number, n: number, m: number, transpose: boolean, data: Float32Array | Int32Array | Uint32Array): void {
    if (location == null || this.#lost) return
    if (!(location instanceof WebGLUniformLocation)) throw new TypeError('expected WebGLUniformLocation')
    if (location.program[OWNER] !== this) return void native.error(this.#c, C.INVALID_OPERATION)
    native.uniform(
      this.#c, location.program[OBJECT], location.index, location.serial, kind, n, m, transpose, new Uint8Array(data.buffer, data.byteOffset, data.byteLength),
    )
  }

  createVertexArray(): WebGLVertexArrayObject | null {
    return this.#wrap(WebGLVertexArrayObject, (this.#lost ? null : native.createVertexArray!(this.#c)))
  }
  _createVertexArrayOES(): WebGLVertexArrayObjectOES | null {
    return this.#wrap(WebGLVertexArrayObjectOES, (this.#lost ? null : native.createVertexArray!(this.#c)))
  }
  deleteVertexArray(vao: WebGLObject | null): void {
    if (vao == null || vao.deleted || vao[OWNER] !== this) return
    vao.deleted = true
    if (!this.#lost) native.deleteVertexArray!(this.#c, vao[OBJECT])
  }
  isVertexArray(vao: WebGLObject | null): boolean {
    return vao instanceof WebGLObject && vao[OWNER] === this && !vao.deleted && !!(this.#lost ? null : native.isVertexArray!(this.#c, vao[OBJECT]))
  }
  bindVertexArray(vao: WebGLObject | null): void {
    if (vao != null && (vao[OWNER] !== this || vao.deleted)) return void native.error(this.#c, C.INVALID_OPERATION)
    if (!this.#lost) native.bindVertexArray!(this.#c, vao ? vao[OBJECT] : 0)
  }

  enableVertexAttribArray(index: number): void {
    if (!this.#lost) native.enableVertexAttrib!(this.#c, index, true)
  }
  disableVertexAttribArray(index: number): void {
    if (!this.#lost) native.enableVertexAttrib!(this.#c, index, false)
  }
  vertexAttribPointer(index: number, size: number, type: number, normalized: boolean, stride: number, offset: number): void {
    if (!this.#lost) native.vertexAttribPointer!(this.#c, index, size, type, !!normalized, stride, offset, false)
  }
  vertexAttribIPointer(index: number, size: number, type: number, stride: number, offset: number): void {
    if (!this.#lost) native.vertexAttribPointer!(this.#c, index, size, type, false, stride, offset, true)
  }
  vertexAttribDivisor(index: number, divisor: number): void {
    if (!this.#lost) native.vertexAttribDivisor!(this.#c, index, divisor)
  }
  vertexAttrib1f(i: number, x: number): void {
    if (!this.#lost) native.vertexAttrib!(this.#c, i, 0, x, 0, 0, 1)
  }
  vertexAttrib2f(i: number, x: number, y: number): void {
    if (!this.#lost) native.vertexAttrib!(this.#c, i, 0, x, y, 0, 1)
  }
  vertexAttrib3f(i: number, x: number, y: number, z: number): void {
    if (!this.#lost) native.vertexAttrib!(this.#c, i, 0, x, y, z, 1)
  }
  vertexAttrib4f(i: number, x: number, y: number, z: number, w: number): void {
    if (!this.#lost) native.vertexAttrib!(this.#c, i, 0, x, y, z, w)
  }
  vertexAttrib1fv(i: number, v: ArrayLike<number>): void {
    if (!this.#lost) native.vertexAttrib!(this.#c, i, 0, v[0], 0, 0, 1)
  }
  vertexAttrib2fv(i: number, v: ArrayLike<number>): void {
    if (!this.#lost) native.vertexAttrib!(this.#c, i, 0, v[0], v[1], 0, 1)
  }
  vertexAttrib3fv(i: number, v: ArrayLike<number>): void {
    if (!this.#lost) native.vertexAttrib!(this.#c, i, 0, v[0], v[1], v[2], 1)
  }
  vertexAttrib4fv(i: number, v: ArrayLike<number>): void {
    if (!this.#lost) native.vertexAttrib!(this.#c, i, 0, v[0], v[1], v[2], v[3])
  }
  vertexAttribI4i(i: number, x: number, y: number, z: number, w: number): void {
    if (!this.#lost) native.vertexAttrib!(this.#c, i, 1, x, y, z, w)
  }
  vertexAttribI4ui(i: number, x: number, y: number, z: number, w: number): void {
    if (!this.#lost) native.vertexAttrib!(this.#c, i, 2, x, y, z, w)
  }
  vertexAttribI4iv(i: number, v: ArrayLike<number>): void {
    if (!this.#lost) native.vertexAttrib!(this.#c, i, 1, v[0], v[1], v[2], v[3])
  }
  vertexAttribI4uiv(i: number, v: ArrayLike<number>): void {
    if (!this.#lost) native.vertexAttrib!(this.#c, i, 2, v[0], v[1], v[2], v[3])
  }
  getVertexAttrib(index: number, name: number): unknown {
    const s = (this.#lost ? null : native.vertexAttribState!(this.#c, index)) as Record<string, unknown> | null
    if (!s) return null
    switch (name) {
      case C.VERTEX_ATTRIB_ARRAY_BUFFER_BINDING:
        return this.#objects.get(s.buffer as number) ?? null
      case C.VERTEX_ATTRIB_ARRAY_ENABLED:
        return s.enabled
      case C.VERTEX_ATTRIB_ARRAY_SIZE:
        return s.size
      case C.VERTEX_ATTRIB_ARRAY_STRIDE:
        return s.stride
      case C.VERTEX_ATTRIB_ARRAY_TYPE:
        return s.type
      case C.VERTEX_ATTRIB_ARRAY_NORMALIZED:
        return s.normalized
      case C.CURRENT_VERTEX_ATTRIB:
        return s.current
      case C.VERTEX_ATTRIB_ARRAY_INTEGER:
        if (this.#webgl2) return s.integer
        break
      case C.VERTEX_ATTRIB_ARRAY_DIVISOR:
        if (this.#webgl2 || this.#extensions.has('ANGLE_instanced_arrays')) return s.divisor
        break
    }
    native.error(this.#c, C.INVALID_ENUM)
    return null
  }
  getVertexAttribOffset(index: number, name: number): number {
    if (name !== C.VERTEX_ATTRIB_ARRAY_POINTER) {
      native.error(this.#c, C.INVALID_ENUM)
      return 0
    }
    const s = (this.#lost ? null : native.vertexAttribState!(this.#c, index)) as { offset: number } | null
    return s?.offset ?? 0
  }

  #draw(mode: number, first: number, count: number, instances: number, type: number, offset: number): void {
    if (this.#lost) return
    this.#drawn = true
    contextHooks.request?.()
    native.draw(this.#c, mode, first, count, instances, type, offset)
  }
  drawArrays(mode: number, first: number, count: number): void {
    this.#draw(mode, first, count, 1, 0, 0)
  }
  drawElements(mode: number, count: number, type: number, offset: number): void {
    if (!type) return void native.error(this.#c, C.INVALID_ENUM)
    this.#draw(mode, 0, count, 1, type, offset)
  }
  drawArraysInstanced(mode: number, first: number, count: number, instances: number): void {
    this.#draw(mode, first, count, instances, 0, 0)
  }
  drawElementsInstanced(mode: number, count: number, type: number, offset: number, instances: number): void {
    if (!type) return void native.error(this.#c, C.INVALID_ENUM)
    this.#draw(mode, 0, count, instances, type, offset)
  }
  clear(mask: number): void {
    if (this.#lost) return
    this.#drawn = true
    contextHooks.request?.()
    native.clear(this.#c, mask)
  }

  readPixels(x: number, y: number, width: number, height: number, format: number, type: number, pixels: ArrayBufferView | number | null, dstOffset = 0): void {
    if (this.#lost) return
    if (pixels == null) return void native.error(this.#c, C.INVALID_VALUE)
    if (typeof pixels === 'number') return void native.error(this.#c, C.INVALID_OPERATION)
    const size = (pixels as unknown as { BYTES_PER_ELEMENT?: number }).BYTES_PER_ELEMENT ?? 1
    const view = new Uint8Array(pixels.buffer, pixels.byteOffset + dstOffset * size, pixels.byteLength - dstOffset * size)
    native.readPixels(this.#c, x, y, width, height, format, type, view)
  }

  getParameter(name: number): unknown {
    if (this.#lost) return null
    const v = (this.#lost ? null : native.parameter!(this.#c, name))
    if (name === C.CURRENT_PROGRAM) return this.#program
    return this.#object(v)
  }

  static {
    webglHooks.objects = (gl, id) => gl.#objects.get(id) ?? null
    webglHooks.wrap = (gl, Kind, id) => gl.#wrap(Kind, id)
    webglHooks.id = (gl, object, Kind) => gl.#id(object, Kind)
    webglHooks.shaderTypes = (gl) => gl.#shaderTypes
    webglHooks.draw = (gl, mode, first, count, instances, type, offset) => gl.#draw(mode, first, count, instances, type, offset)
    webglHooks.webgl2 = (gl) => gl.#webgl2
  }
}

export class WebGLRenderingContext extends WebGLContextBase {}
constants(WebGLRenderingContext, WEBGL1)
tag(WebGLRenderingContext)
