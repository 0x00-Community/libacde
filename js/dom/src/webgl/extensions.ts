import { host } from '../core/host'
import type { WebGLContextBase } from './context'
import { type WebGLObject, WebGLVertexArrayObjectOES } from './objects'
import { webglVertexArrays } from './vertexarrays'
import { contextHooks, webglContextId as CONTEXT, webglEnums as C, webglHooks, webglNative as native } from './shared'

function plain(name: string, table: Record<string, number> = {}): object {
  const ext = Object.create(null)
  for (const [k, v] of Object.entries(table)) Object.defineProperty(ext, k, { value: v, enumerable: true })
  Object.defineProperty(ext, Symbol.toStringTag, { value: name })
  return ext
}

export function webglExtension(gl: WebGLContextBase, name: string): object {
  switch (name) {
    case 'ANGLE_instanced_arrays':
      return Object.assign(plain('ANGLEInstancedArrays', { VERTEX_ATTRIB_ARRAY_DIVISOR_ANGLE: 0x88fe }), {
        drawArraysInstancedANGLE: (m: number, f: number, c: number, p: number) => webglHooks.draw(gl, m, f, c, p, 0, 0),
        drawElementsInstancedANGLE: (m: number, c: number, t: number, o: number, p: number) => webglHooks.draw(gl, m, 0, c, p, t, o),
        vertexAttribDivisorANGLE: (i: number, d: number) => { if (gl[CONTEXT] >= 0) native.vertexAttribDivisor!(gl[CONTEXT], i, d) },
      })
    case 'OES_vertex_array_object':
      return Object.assign(plain('OESVertexArrayObject', { VERTEX_ARRAY_BINDING_OES: 0x85b5 }), {
        createVertexArrayOES: () => webglVertexArrays.create(gl, WebGLVertexArrayObjectOES),
        deleteVertexArrayOES: (v: WebGLObject | null) => webglVertexArrays.delete(gl, v),
        isVertexArrayOES: (v: WebGLObject | null) => webglVertexArrays.is(gl, v),
        bindVertexArrayOES: (v: WebGLObject | null) => webglVertexArrays.bind(gl, v),
      })
    case 'WEBGL_draw_buffers': {
      const table: Record<string, number> = { MAX_COLOR_ATTACHMENTS_WEBGL: 0x8cdf, MAX_DRAW_BUFFERS_WEBGL: 0x8824 }
      for (let i = 0; i < 16; i++) {
        table[`COLOR_ATTACHMENT${i}_WEBGL`] = 0x8ce0 + i
        table[`DRAW_BUFFER${i}_WEBGL`] = 0x8825 + i
      }
      return Object.assign(plain('WEBGLDrawBuffers', table), {
        drawBuffersWEBGL: (buffers: Iterable<number>) => {
          if (gl[CONTEXT] >= 0) native.drawBuffers!(gl[CONTEXT], new Uint8Array(new Uint32Array(Array.from(buffers)).buffer))
        },
      })
    }
    case 'WEBGL_lose_context':
      return Object.assign(plain('WEBGLLoseContext'), {
        loseContext: () => {
          if (gl[CONTEXT] >= 0) native.loseContext!(gl[CONTEXT])
          contextHooks.lose(gl)
        },
        restoreContext: () => {
          if (gl[CONTEXT] >= 0) return native.error(gl[CONTEXT], C.INVALID_OPERATION)
          host.setTimer(0, () => contextHooks.restore(gl), true)
        },
      })
    case 'WEBGL_multi_draw':
      return Object.assign(plain('WEBGLMultiDraw'), {
        multiDrawArraysWEBGL: (m: number, f: ArrayLike<number>, fo: number, c: ArrayLike<number>, co: number, n: number) => {
          for (let i = 0; i < n; i++) webglHooks.draw(gl, m, (f[fo + i] ?? 0), (c[co + i] ?? 0), 1, 0, 0)
        },
        multiDrawElementsWEBGL: (m: number, c: ArrayLike<number>, co: number, t: number, o: ArrayLike<number>, oo: number, n: number) => {
          for (let i = 0; i < n; i++) webglHooks.draw(gl, m, 0, (c[co + i] ?? 0), 1, t, (o[oo + i] ?? 0))
        },
        multiDrawArraysInstancedWEBGL: (
          m: number, f: ArrayLike<number>, fo: number, c: ArrayLike<number>, co: number, p: ArrayLike<number>, po: number, n: number,
        ) => {
          for (let i = 0; i < n; i++) webglHooks.draw(gl, m, (f[fo + i] ?? 0), (c[co + i] ?? 0), (p[po + i] ?? 0), 0, 0)
        },
        multiDrawElementsInstancedWEBGL: (
          m: number, c: ArrayLike<number>, co: number, t: number, o: ArrayLike<number>, oo: number, p: ArrayLike<number>, po: number, n: number,
        ) => {
          for (let i = 0; i < n; i++) webglHooks.draw(gl, m, 0, (c[co + i] ?? 0), (p[po + i] ?? 0), t, (o[oo + i] ?? 0))
        },
      })
    case 'OES_texture_half_float':
      return plain('OESTextureHalfFloat', { HALF_FLOAT_OES: 0x8d61 })
    case 'WEBGL_depth_texture':
      return plain('WEBGLDepthTexture', { UNSIGNED_INT_24_8_WEBGL: 0x84fa })
    case 'EXT_blend_minmax':
      return plain('EXTBlendMinMax', { MIN_EXT: 0x8007, MAX_EXT: 0x8008 })
    case 'EXT_texture_filter_anisotropic':
      return plain('EXTTextureFilterAnisotropic', { TEXTURE_MAX_ANISOTROPY_EXT: 0x84fe, MAX_TEXTURE_MAX_ANISOTROPY_EXT: 0x84ff })
    case 'WEBGL_debug_renderer_info':
      return plain('WEBGLDebugRendererInfo', { UNMASKED_VENDOR_WEBGL: 0x9245, UNMASKED_RENDERER_WEBGL: 0x9246 })
    case 'EXT_sRGB':
      return plain('EXTsRGB', { SRGB_EXT: 0x8c40, SRGB_ALPHA_EXT: 0x8c42, SRGB8_ALPHA8_EXT: 0x8c43, FRAMEBUFFER_ATTACHMENT_COLOR_ENCODING_EXT: 0x8210 })
    case 'OES_standard_derivatives':
      return plain('OESStandardDerivatives', { FRAGMENT_SHADER_DERIVATIVE_HINT_OES: 0x8b8b })
    case 'EXT_color_buffer_half_float':
      return plain(
        'EXTColorBufferHalfFloat',
        { RGBA16F_EXT: 0x881a, RGB16F_EXT: 0x881b, FRAMEBUFFER_ATTACHMENT_COMPONENT_TYPE_EXT: 0x8211, UNSIGNED_NORMALIZED_EXT: 0x8c17 },
      )
    case 'WEBGL_color_buffer_float':
      return plain('WEBGLColorBufferFloat', { RGBA32F_EXT: 0x8814, FRAMEBUFFER_ATTACHMENT_COMPONENT_TYPE_EXT: 0x8211, UNSIGNED_NORMALIZED_EXT: 0x8c17 })
    case 'KHR_parallel_shader_compile':
      return plain('KHRParallelShaderCompile', { COMPLETION_STATUS_KHR: 0x91b1 })
    case 'EXT_texture_norm16':
      return plain(
        'EXTTextureNorm16',
        {
          R16_EXT: 0x822a, RG16_EXT: 0x822c, RGB16_EXT: 0x8054, RGBA16_EXT: 0x805b, R16_SNORM_EXT: 0x8f98, RG16_SNORM_EXT: 0x8f99, RGB16_SNORM_EXT: 0x8f9a,
          RGBA16_SNORM_EXT: 0x8f9b,
        },
      )
    case 'WEBGL_compressed_texture_s3tc':
      return plain(
        'WEBGLCompressedTextureS3TC',
        {
          COMPRESSED_RGB_S3TC_DXT1_EXT: 0x83f0, COMPRESSED_RGBA_S3TC_DXT1_EXT: 0x83f1, COMPRESSED_RGBA_S3TC_DXT3_EXT: 0x83f2,
          COMPRESSED_RGBA_S3TC_DXT5_EXT: 0x83f3,
        },
      )
    case 'WEBGL_compressed_texture_s3tc_srgb':
      return plain(
        'WEBGLCompressedTextureS3TCsRGB',
        {
          COMPRESSED_SRGB_S3TC_DXT1_EXT: 0x8c4c, COMPRESSED_SRGB_ALPHA_S3TC_DXT1_EXT: 0x8c4d, COMPRESSED_SRGB_ALPHA_S3TC_DXT3_EXT: 0x8c4e,
          COMPRESSED_SRGB_ALPHA_S3TC_DXT5_EXT: 0x8c4f,
        },
      )
    case 'EXT_texture_compression_rgtc':
      return plain(
        'EXTTextureCompressionRGTC',
        {
          COMPRESSED_RED_RGTC1_EXT: 0x8dbb, COMPRESSED_SIGNED_RED_RGTC1_EXT: 0x8dbc, COMPRESSED_RED_GREEN_RGTC2_EXT: 0x8dbd,
          COMPRESSED_SIGNED_RED_GREEN_RGTC2_EXT: 0x8dbe,
        },
      )
    case 'EXT_texture_compression_bptc':
      return plain(
        'EXTTextureCompressionBPTC',
        {
          COMPRESSED_RGBA_BPTC_UNORM_EXT: 0x8e8c, COMPRESSED_SRGB_ALPHA_BPTC_UNORM_EXT: 0x8e8d, COMPRESSED_RGB_BPTC_SIGNED_FLOAT_EXT: 0x8e8e,
          COMPRESSED_RGB_BPTC_UNSIGNED_FLOAT_EXT: 0x8e8f,
        },
      )
    case 'WEBGL_compressed_texture_etc':
      return plain('WEBGLCompressedTextureETC', {
        COMPRESSED_R11_EAC: 0x9270, COMPRESSED_SIGNED_R11_EAC: 0x9271, COMPRESSED_RG11_EAC: 0x9272, COMPRESSED_SIGNED_RG11_EAC: 0x9273,
        COMPRESSED_RGB8_ETC2: 0x9274, COMPRESSED_SRGB8_ETC2: 0x9275,
        COMPRESSED_RGB8_PUNCHTHROUGH_ALPHA1_ETC2: 0x9276, COMPRESSED_SRGB8_PUNCHTHROUGH_ALPHA1_ETC2: 0x9277, COMPRESSED_RGBA8_ETC2_EAC: 0x9278,
        COMPRESSED_SRGB8_ALPHA8_ETC2_EAC: 0x9279,
      })
    case 'WEBGL_compressed_texture_astc': {
      const sizes = ['4x4', '5x4', '5x5', '6x5', '6x6', '8x5', '8x6', '8x8', '10x5', '10x6', '10x8', '10x10', '12x10', '12x12']
      const table: Record<string, number> = {}
      sizes.forEach((s, i) => {
        table[`COMPRESSED_RGBA_ASTC_${s}_KHR`] = 0x93b0 + i
        table[`COMPRESSED_SRGB8_ALPHA8_ASTC_${s}_KHR`] = 0x93d0 + i
      })
      return Object.assign(plain('WEBGLCompressedTextureASTC', table), { getSupportedProfiles: () => ['ldr'] })
    }
    default:
      return plain(name.replace(/_/g, ''))
  }
}
