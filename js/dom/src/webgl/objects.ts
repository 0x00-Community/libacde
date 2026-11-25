import { Event } from '../core/event'
import { tag } from '../core/host'
import { WEBGL2 } from './constants'
import { type Base, webglGeneration as GENERATION, webglObjectId as OBJECT, webglOwner as OWNER, webglToken as TOKEN } from './shared'

export class WebGLObject {
  readonly [OBJECT]: number
  readonly [OWNER]: Base
  [GENERATION] = 0
  deleted = false
  constructor(token: symbol, owner: Base, id: number) {
    if (token !== TOKEN) throw new TypeError('Illegal constructor')
    this[OWNER] = owner
    this[OBJECT] = id
  }
}
tag(WebGLObject)

export class WebGLBuffer extends WebGLObject {}
export class WebGLTexture extends WebGLObject {}
export class WebGLFramebuffer extends WebGLObject {}
export class WebGLRenderbuffer extends WebGLObject {}
export class WebGLShader extends WebGLObject {
  compiled = false
  attached = 0
}
export class WebGLProgram extends WebGLObject {
  linked = false
  validated = false
  serial = 0
  varyings: string[] = []
  bufferMode = WEBGL2.INTERLEAVED_ATTRIBS
}
export class WebGLVertexArrayObject extends WebGLObject {}
export class WebGLVertexArrayObjectOES extends WebGLObject {}
export class WebGLQuery extends WebGLObject {
  target = 0
  ended = -1
}
export class WebGLSampler extends WebGLObject {}
export class WebGLSync extends WebGLObject {
  created = -1
}

export class WebGLTransformFeedback extends WebGLObject {}
const webglObjectKinds = [
  WebGLBuffer, WebGLTexture, WebGLFramebuffer, WebGLRenderbuffer, WebGLShader, WebGLProgram, WebGLVertexArrayObject, WebGLVertexArrayObjectOES, WebGLQuery,
  WebGLSampler, WebGLSync, WebGLTransformFeedback,
]
for (const cls of webglObjectKinds) tag(cls)

export class WebGLUniformLocation {
  readonly program: WebGLProgram
  readonly index: number
  readonly serial: number
  constructor(token: symbol, program: WebGLProgram, index: number, serial: number) {
    if (token !== TOKEN) throw new TypeError('Illegal constructor')
    this.program = program
    this.index = index
    this.serial = serial
  }
}
tag(WebGLUniformLocation)

export class WebGLActiveInfo {
  readonly size: number
  readonly type: number
  readonly name: string
  constructor(token: symbol, size: number, type: number, name: string) {
    if (token !== TOKEN) throw new TypeError('Illegal constructor')
    this.size = size
    this.type = type
    this.name = name
  }
}
tag(WebGLActiveInfo)

export class WebGLShaderPrecisionFormat {
  readonly rangeMin: number
  readonly rangeMax: number
  readonly precision: number
  constructor(token: symbol, rangeMin: number, rangeMax: number, precision: number) {
    if (token !== TOKEN) throw new TypeError('Illegal constructor')
    this.rangeMin = rangeMin
    this.rangeMax = rangeMax
    this.precision = precision
  }
}
tag(WebGLShaderPrecisionFormat)

export class WebGLContextEvent extends Event {
  readonly statusMessage: string
  constructor(type: string, init: { statusMessage?: string; bubbles?: boolean; cancelable?: boolean; composed?: boolean } = {}) {
    super(type, init)
    this.statusMessage = String(init.statusMessage ?? '')
  }
}
tag(WebGLContextEvent)
