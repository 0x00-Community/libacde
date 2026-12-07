import assert from 'node:assert/strict'
import { test } from 'node:test'
import type { WebglNative } from '../src/webgl/index.ts'
import { page } from './harness.ts'

function gpu(): { native: WebglNative; done: Array<() => void> } {
  const done: Array<() => void> = []
  let pending = 0
  const calls: Record<string, unknown> = {
    create: () => 1,
    present: () => true,
    done: () => {
      pending++
      done.push(() => pending--)
    },
    inFlight: () => pending,
    onLost: () => {},
    getError: () => 0,
    supported: () => [],
    drawingSize: () => [300, 150],
  }
  const native = new Proxy(calls, { get: (target, name) => target[name as string] ?? (() => undefined) }) as unknown as WebglNative
  return { native, done }
}

test('webgl: animation frames wait while two presented frames are still on the GPU', async () => {
  const { native, done } = gpu()
  using web = await page('<!doctype html><html><body><canvas id="c"></canvas></body></html>', { webgl: native })
  web.run(`
    const gl = document.getElementById('c').getContext('webgl')
    globalThis.ticks = 0
    const tick = () => { ticks++; gl.clear(gl.COLOR_BUFFER_BIT); requestAnimationFrame(tick) }
    requestAnimationFrame(tick)
  `)
  web.frame()
  web.frame()
  assert.equal(web.run('ticks'), 2)
  assert.equal(done.length, 2, 'each frame that drew asked for its GPU completion')
  web.frame()
  web.frame()
  assert.equal(web.run('ticks'), 2, 'no callbacks while two frames are in flight')
  assert.equal(done.length, 2, 'a frame that ran no callbacks presented nothing')
  done[0]!()
  await web.wait()
  web.frame()
  assert.equal(web.run('ticks'), 3, 'the oldest frame finished on the GPU, so the page draws again')
})

test('webgl: both contexts have the texture unit constants TEXTURE0 to TEXTURE31', async () => {
  const { native } = gpu()
  using web = await page('<!doctype html><html><body><canvas id="c"></canvas></body></html>', { webgl: native })
  const units = web.json(`(() => {
    const gl = document.getElementById('c').getContext('webgl')
    return [WebGLRenderingContext.TEXTURE0, WebGLRenderingContext.TEXTURE31, gl.TEXTURE1, WebGL2RenderingContext.TEXTURE5, WebGL2RenderingContext.prototype.TEXTURE31]
  })()`)
  assert.deepEqual(units, [0x84c0, 0x84df, 0x84c1, 0x84c5, 0x84df])
})

test('webgl: WebGL1 has no WebGL2 methods, and OES_vertex_array_object works after a library swaps them in', async () => {
  const { native } = gpu()
  const bound: number[] = []
  const vertexArrays = { supported: () => ['OES_vertex_array_object'], createVertexArray: () => 7, bindVertexArray: (_: number, id: number) => bound.push(id) }
  Object.assign(native, vertexArrays)
  using web = await page('<!doctype html><html><body><canvas id="a"></canvas><canvas id="b"></canvas></body></html>', { webgl: native })
  const seen = web.json(`(() => {
    const gl = document.getElementById('a').getContext('webgl')
    const only2 = ['bindVertexArray', 'createVertexArray', 'deleteVertexArray', 'isVertexArray', 'drawArraysInstanced', 'drawElementsInstanced',
      'vertexAttribDivisor', 'vertexAttribIPointer', 'vertexAttribI4i', 'vertexAttribI4ui', 'uniform1ui', 'uniformMatrix2x3fv']
    const missing = only2.filter((name) => !(name in gl))
    const gl2 = document.getElementById('b').getContext('webgl2')
    const present = only2.filter((name) => typeof gl2[name] === 'function')
    const ext = gl.getExtension('OES_vertex_array_object')
    gl.createVertexArray = () => ext.createVertexArrayOES()
    gl.bindVertexArray = (vao) => ext.bindVertexArrayOES(vao)
    const vao = gl.createVertexArray()
    gl.bindVertexArray(vao)
    gl.bindVertexArray(null)
    return { missing: missing.length, present: present.length, total: only2.length, kind: vao.constructor.name }
  })()`)
  assert.deepEqual(seen, { missing: 12, present: 12, total: 12, kind: 'WebGLVertexArrayObjectOES' })
  assert.deepEqual(bound, [7, 0], 'the extension bound through the context, not through the swapped-in method')
})

function recording(): { native: WebglNative; calls: Array<[string, ...unknown[]]> } {
  const calls: Array<[string, ...unknown[]]> = []
  let next = 1
  const known: Record<string, (...args: unknown[]) => unknown> = {
    create: (...args) => {
      calls.push(['create', ...args])
      return next++
    },
    present: (...args) => {
      calls.push(['present', ...args])
      return true
    },
    resize: (...args) => void calls.push(['resize', ...args]),
    texImageSource: (...args) => void calls.push(['texImageSource', ...args]),
    inFlight: () => 0,
    getError: () => 0,
    supported: () => [],
  }
  const native = new Proxy(known, { get: (target, name) => target[name as string] ?? (() => undefined) }) as unknown as WebglNative
  return { native, calls }
}

const blank = '<!doctype html><html><body></body></html>'

test('webgl: an OffscreenCanvas gets one WebGL context, bound to its own surface', async () => {
  const { native, calls } = recording()
  using web = await page(blank, { webgl: native })
  const seen = web.json(`(() => {
    const offscreen = new OffscreenCanvas(40, 30)
    const gl = offscreen.getContext('webgl')
    return [gl instanceof WebGLRenderingContext, gl.canvas === offscreen, offscreen.getContext('webgl') === gl,
      offscreen.getContext('webgl2'), offscreen.getContext('2d'), new OffscreenCanvas(1, 1).getContext('webgl2', { alpha: false, depth: false, stencil: true }) instanceof WebGL2RenderingContext]
  })()`)
  assert.deepEqual(seen, [true, true, true, null, null, true])
  const created = calls.filter(([name]) => name === 'create')
  assert.equal(created.length, 2)
  const defaults = {
    alpha: true, depth: true, stencil: false, antialias: true,
    premultipliedAlpha: true, preserveDrawingBuffer: false, powerPreference: 'default',
    failIfMajorPerformanceCaveat: false, desynchronized: false, xrCompatible: false,
  }
  const attributes = ([, , webgl2, config, width, height]: (typeof created)[number]) =>
    [webgl2, { ...config as Record<string, unknown> }, width, height]
  assert.deepEqual(attributes(created[0]!), [false, defaults, 40, 30])
  assert.deepEqual(attributes(created[1]!), [true, { ...defaults, alpha: false, depth: false, stencil: true }, 1, 1])
  assert.notEqual(created[0]![1], created[1]![1], 'each OffscreenCanvas has a surface of its own')
})

test('webgl: a 2D OffscreenCanvas has no WebGL context', async () => {
  const { native } = recording()
  using web = await page(blank, { webgl: native })
  assert.equal(web.json(`(() => { const o = new OffscreenCanvas(4, 4); o.getContext('2d'); return o.getContext('webgl') })()`), null)
})

test('webgl: transferToImageBitmap presents the drawing, resizing reaches the context, and the canvas is a texture source', async () => {
  const { native, calls } = recording()
  using web = await page(blank, { webgl: native })
  const size = web.json(`(() => {
    const offscreen = new OffscreenCanvas(8, 6)
    const gl = offscreen.getContext('webgl')
    gl.clear(gl.COLOR_BUFFER_BIT)
    const bitmap = offscreen.transferToImageBitmap()
    offscreen.width = 16
    const other = new OffscreenCanvas(2, 2).getContext('webgl2')
    other.texImage2D(other.TEXTURE_2D, 0, other.RGBA, other.RGBA, other.UNSIGNED_BYTE, offscreen)
    return [bitmap.width, bitmap.height]
  })()`)
  assert.deepEqual(size, [8, 6])
  const surface = calls.find(([name]) => name === 'create')![1]
  assert.deepEqual(calls.find(([name]) => name === 'present'), ['present', 1])
  assert.deepEqual(calls.find(([name]) => name === 'resize'), ['resize', 1, 16, 6])
  const upload = calls.find(([name]) => name === 'texImageSource')!
  assert.deepEqual([upload[7], upload[8]], [0, surface], 'the upload names the OffscreenCanvas surface')
})
