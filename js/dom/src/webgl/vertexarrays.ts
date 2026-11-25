import { WebGLObject } from './objects'
import {
  contextHooks, webglContextId as CONTEXT, webglEnums as C, webglHooks, webglNative as native, webglObjectId as OBJECT, webglOwner as OWNER,
} from './shared'
import type { Base } from './shared'

export const webglVertexArrays = {
  create<T extends WebGLObject>(gl: Base, Kind: new (token: symbol, owner: Base, id: number) => T): T | null {
    return webglHooks.wrap(gl, Kind, gl[CONTEXT] < 0 ? null : (native.createVertexArray!(gl[CONTEXT]) as number | null))
  },
  delete(gl: Base, vao: WebGLObject | null): void {
    if (vao == null || vao.deleted || vao[OWNER] !== gl) return
    vao.deleted = true
    if (gl[CONTEXT] >= 0) native.deleteVertexArray!(gl[CONTEXT], vao[OBJECT])
  },
  is(gl: Base, vao: WebGLObject | null): boolean {
    return vao instanceof WebGLObject && vao[OWNER] === gl && !vao.deleted && gl[CONTEXT] >= 0 && !!native.isVertexArray!(gl[CONTEXT], vao[OBJECT])
  },
  bind(gl: Base, vao: WebGLObject | null): void {
    if (vao != null && (vao[OWNER] !== gl || vao.deleted)) return void native.error(contextHooks.id(gl), C.INVALID_OPERATION)
    if (gl[CONTEXT] >= 0) native.bindVertexArray!(gl[CONTEXT], vao ? vao[OBJECT] : 0)
  },
}
