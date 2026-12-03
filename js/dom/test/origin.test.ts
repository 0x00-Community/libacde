import assert from 'node:assert/strict'
import { test } from 'node:test'
import { page, type Web } from './harness.ts'

const FAKE = `__acdeDom.installBackendTransport({
  port: 3000,
  request(to, method, path, headers, body, on) {
    const p = typeof to === 'string' ? new URL(to).pathname : path
    setTimeout(() => {
      if (p === '/away.png') on({ type: 'head', status: 302, statusText: 'Found', headers: [['location', 'https://img.example.com/a.png']] })
      else {
        const cors = p === '/open.png' ? [['access-control-allow-origin', '*']] : p === '/creds.png' ? [['access-control-allow-origin', 'http://acde.local'], ['access-control-allow-credentials', 'true']] : []
        on({ type: 'head', status: 200, statusText: 'OK', headers: [['content-type', 'image/png'], ...cors] })
        on({ type: 'chunk', data: new TextEncoder().encode('PNG') })
        on({ type: 'end' })
      }
    }, 1)
    return 1
  },
  abort() {},
  websocket() { throw new Error('no') },
  send() {},
  close() {},
})`

const READS = `(() => {
  const out = {}
  const tries = {
    getImageData: () => ctx.getImageData(0, 0, 1, 1),
    toDataURL: () => c.toDataURL(),
    toBlob: () => c.toBlob(() => {}),
    captureStream: () => c.captureStream(),
  }
  for (const [name, read] of Object.entries(tries)) {
    try { read(); out[name] = 'ok' } catch (e) { out[name] = e.name }
  }
  return out
})()`

const CLEAN = { getImageData: 'ok', toDataURL: 'ok', toBlob: 'ok', captureStream: 'ok' }
const TAINTED = { getImageData: 'SecurityError', toDataURL: 'SecurityError', toBlob: 'SecurityError', captureStream: 'SecurityError' }

function canvas(web: Web): void {
  web.run(`globalThis.c = document.createElement('canvas'); document.body.append(c); globalThis.ctx = c.getContext('2d')`)
}

function decoded(web: Web, name: string, clean: boolean): void {
  const id = web.internals.idOf(web.run(name))
  web.dom.images.set(id, [2, 3, 1])
  if (clean) web.dom.cleanImages.add(id)
  else web.dom.cleanImages.delete(id)
}

test('a canvas that draws an image whose decoded answer was not CORS-same-origin is tainted', async () => {
  using web = await page()
  canvas(web)
  web.run(`globalThis.own = new Image(); own.src = '/media/own.png'; globalThis.data = new Image(); data.src = 'data:image/png;base64,AAAA'`)
  decoded(web, 'own', true)
  decoded(web, 'data', true)
  web.run(`ctx.drawImage(own, 0, 0); ctx.drawImage(data, 0, 0)`)
  assert.deepEqual(web.json(READS), CLEAN, 'clean decoded images keep the canvas clean')
  web.run(`globalThis.far = new Image(); far.src = 'https://img.example.com/a.png'`)
  decoded(web, 'far', false)
  web.run(`ctx.drawImage(far, 0, 0)`)
  assert.deepEqual(web.json(READS), TAINTED)
})

test('pointing src at a same-origin URL after a cross-origin load does not clean the pixels (swap after load)', async () => {
  using web = await page()
  canvas(web)
  web.run(`globalThis.swap = new Image(); swap.src = 'https://img.example.com/a.png'`)
  decoded(web, 'swap', false)
  web.run(`swap.src = '/media/own.png'; swap.srcset = '/media/own.png 1x'; ctx.drawImage(swap, 0, 0)`)
  assert.deepEqual(web.json(READS), TAINTED, 'the decoded pixels decide, not the attributes')
  canvas(web)
  web.run(`globalThis.set = new Image(); set.srcset = '/media/a.png 1x, https://img.example.com/b.png 2x'; ctx.drawImage(set, 0, 0)`)
  assert.deepEqual(web.json(READS), CLEAN, 'blitz does not pick srcset candidates yet: an image with only a srcset has nothing decoded, so nothing is drawn')
  canvas(web)
  web.run(`globalThis.none = new Image(); none.src = '/media/own.png'; ctx.drawImage(none, 0, 0)`)
  assert.deepEqual(web.json(READS), CLEAN, 'an image still loading draws nothing, so it taints nothing (as in Chrome)')
})

test('an image with nothing decoded draws nothing; a broken one throws, as in Chrome', async () => {
  using web = await page()
  canvas(web)
  web.run(`globalThis.held = new Image(); held.src = 'https://img.example.com/held.png'; globalThis.empty = new Image()`)
  const id = web.internals.idOf(web.run('held'))
  const ops = `((img) => {
    const out = {}
    const t = (name, f) => { try { const v = f(); out[name] = v === undefined ? 'ok' : v === null ? 'null' : v.constructor.name } catch (e) { out[name] = e.name + ': ' + e.message } }
    t('drawImage', () => ctx.drawImage(img, 0, 0))
    t('createPattern', () => ctx.createPattern(img, 'repeat'))
    t('VideoFrame', () => new VideoFrame(img, { timestamp: 0 }))
    return out
  })`
  const pending = { drawImage: 'ok', createPattern: 'null', VideoFrame: "InvalidStateError: Failed to construct 'VideoFrame': Invalid source state" }
  assert.deepEqual(web.json(`${ops}(held)`), pending, 'still loading')
  assert.deepEqual(web.json(`${ops}(empty)`), pending, 'no src')
  const bitmap = (name: string) => web.run<Promise<string>>(`createImageBitmap(${name}).then(() => 'ok', (e) => e.name + ': ' + e.message)`)
  const unusable = "InvalidStateError: Failed to execute 'createImageBitmap' on 'Window': The image source is not usable."
  assert.deepEqual([await bitmap('held'), await bitmap('empty')], [unusable, unusable], 'not waited for, as in Chrome')
  assert.deepEqual(web.json(READS), CLEAN)
  web.dom._imageDone(id, [0, 0, 2])
  web.frame()
  assert.deepEqual(web.json(`${ops}(held)`), {
    drawImage: "InvalidStateError: Failed to execute 'drawImage' on 'CanvasRenderingContext2D': The HTMLImageElement provided is in the 'broken' state.",
    createPattern: "InvalidStateError: Failed to execute 'createPattern' on 'CanvasRenderingContext2D': Source image is in the 'broken' state.",
    VideoFrame: "SecurityError: Failed to construct 'VideoFrame': VideoFrames can't be created from tainted sources.",
  }, 'broken (Chrome counts a broken image as tainted for VideoFrame)')
  assert.equal(await bitmap('held'), "InvalidStateError: Failed to execute 'createImageBitmap' on 'Window': The HTMLImageElement provided is in the 'broken' state.")
  assert.deepEqual(web.json(READS), CLEAN)
  const sourceClean = web.run<string>(`(() => { const gl = document.createElement('canvas').getContext('webgl'); if (!gl) return 'no webgl'
    try { gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, held); gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, empty); return 'ok' } catch (e) { return e.name } })()`)
  assert.ok(sourceClean === 'ok' || sourceClean === 'no webgl', `texImage2D of an image with no pixels is no SecurityError: ${sourceClean}`)
})

test('a pattern of an <img> holds the pixels it had when made, tainted as they were', async () => {
  using web = await page()
  canvas(web)
  web.run(`globalThis.pic = new Image(); pic.src = '/media/own.png'`)
  decoded(web, 'pic', true)
  web.run(`globalThis.pattern = ctx.createPattern(pic, 'repeat')`)
  decoded(web, 'pic', false)
  web.run(`ctx.fillStyle = pattern; ctx.fillRect(0, 0, 1, 1)`)
  assert.deepEqual(web.json(READS), CLEAN, 'the image turned opaque after the pattern was made: the pattern still holds the clean copy')
  canvas(web)
  web.run(`ctx.fillStyle = ctx.createPattern(pic, 'repeat')`)
  assert.deepEqual(web.json(READS), TAINTED, 'a pattern made from the opaque image taints')
})

test('an image of the page origin redirected to another origin loads as an opaque answer', async () => {
  using web = await page()
  web.run(FAKE)
  web.dom.loader!(1, 'http://acde.local/away.png', 'image', '')
  web.dom.loader!(2, 'http://acde.local/here.png', 'image', '')
  for (let i = 0; i < 50 && web.dom.loads.size < 2; i++) await web.wait(2)
  assert.deepEqual([web.dom.opaqueLoads.has(1), web.dom.opaqueLoads.has(2)], [true, false], 'the render records the first as not origin-clean')
})

test('a placeholder canvas is not clean until its OffscreenCanvas side says so', async () => {
  using web = await page()
  web.run(`globalThis.p = document.createElement('canvas'); document.body.append(p); globalThis.off = p.transferControlToOffscreen()`)
  const names = web.json<string[]>(`(() => {
    const out = []
    for (const read of [() => p.toDataURL(), () => p.toBlob(() => {}), () => p.captureStream()]) {
      try { read(); out.push('ok') } catch (e) { out.push(e.name) }
    }
    return out
  })()`)
  assert.deepEqual(names, ['SecurityError', 'SecurityError', 'SecurityError'], 'Chrome exports a placeholder; here only once it is known clean')
  canvas(web)
  web.run(`ctx.drawImage(p, 0, 0)`)
  assert.deepEqual(web.json(READS), TAINTED, 'drawing a placeholder nobody confirmed clean taints')
  web.dom.cleanPlaceholders.add(web.internals.idOf(web.run('p')))
  canvas(web)
  web.run(`ctx.drawImage(p, 0, 0)`)
  assert.deepEqual(web.json(READS), CLEAN, 'once its frames came clean it draws clean')
  assert.equal(web.json(`(() => { try { p.toDataURL(); return 'ok' } catch (e) { return e.name } })()`), 'ok')
})

test('taint travels: patterns, other canvases, ImageBitmaps, VideoFrames, OffscreenCanvas, cloning', async () => {
  using web = await page()
  web.run(`globalThis.far = new Image(); far.src = 'https://img.example.com/a.png'`)
  decoded(web, 'far', false)
  web.run(`globalThis.dirty = document.createElement('canvas'); dirty.getContext('2d').drawImage(far, 0, 0)`)
  canvas(web)
  web.run(`ctx.fillStyle = ctx.createPattern(dirty, 'repeat')`)
  assert.deepEqual(web.json(READS), TAINTED, 'a pattern of a tainted canvas taints when it becomes a style')
  canvas(web)
  web.run(`ctx.drawImage(dirty, 0, 0)`)
  assert.deepEqual(web.json(READS), TAINTED, 'drawing a tainted canvas taints')
  const bitmap = await web.run<Promise<string>>(`createImageBitmap(dirty).then((b) => {
    globalThis.b = b
    const o = new OffscreenCanvas(2, 2)
    o.getContext('2d').drawImage(b, 0, 0)
    const names = []
    try { structuredClone(b); names.push('cloned') } catch (e) { names.push(e.name) }
    try { new VideoFrame(dirty, { timestamp: 0 }); names.push('frame') } catch (e) { names.push(e.name) }
    return o.convertToBlob().then(() => names.concat('blob'), (e) => names.concat(e.name))
  }).then(JSON.stringify)`)
  assert.deepEqual(JSON.parse(bitmap), ['DataCloneError', 'SecurityError', 'SecurityError'])
  canvas(web)
  web.run(`globalThis.clean = document.createElement('canvas'); clean.getContext('2d').fillRect(0, 0, 1, 1); ctx.drawImage(clean, 0, 0)`)
  assert.deepEqual(web.json(READS), CLEAN, 'a clean canvas stays clean')
})

test("the errors are Chrome's", async () => {
  using web = await page()
  canvas(web)
  web.run(`globalThis.far = new Image(); far.src = 'https://img.example.com/a.png'`)
  decoded(web, 'far', false)
  web.run(`ctx.drawImage(far, 0, 0)`)
  const messages = await web.run<Promise<string>>(`(async () => {
    const out = {}
    const t = { getImageData: () => ctx.getImageData(0, 0, 1, 1), toDataURL: () => c.toDataURL(), toBlob: () => c.toBlob(() => {}), captureStream: () => c.captureStream() }
    for (const [k, f] of Object.entries(t)) { try { f(); out[k] = 'ok' } catch (e) { out[k] = e.name + ': ' + e.message } }
    const o = new OffscreenCanvas(2, 2); o.getContext('2d').drawImage(c, 0, 0)
    try { await o.convertToBlob(); out.convertToBlob = 'ok' } catch (e) { out.convertToBlob = e.name + ': ' + e.message }
    const b = await createImageBitmap(c)
    try { structuredClone(b); out.clone = 'ok' } catch (e) { out.clone = e.name + ': ' + e.message }
    try { new VideoFrame(c, { timestamp: 0 }); out.frame = 'ok' } catch (e) { out.frame = e.name + ': ' + e.message }
    return JSON.stringify(out)
  })()`)
  assert.deepEqual(JSON.parse(messages), {
    getImageData: "SecurityError: Failed to execute 'getImageData' on 'CanvasRenderingContext2D': The canvas has been tainted by cross-origin data.",
    toDataURL: "SecurityError: Failed to execute 'toDataURL' on 'HTMLCanvasElement': Tainted canvases may not be exported.",
    toBlob: "SecurityError: Failed to execute 'toBlob' on 'HTMLCanvasElement': Tainted canvases may not be exported.",
    captureStream: "SecurityError: Failed to execute 'captureStream' on 'HTMLCanvasElement': Canvas is not origin-clean.",
    convertToBlob: "SecurityError: Failed to execute 'convertToBlob' on 'OffscreenCanvas': A tainted OffscreenCanvas may not be exported.",
    clone: 'DataCloneError: Non-origin-clean ImageBitmap cannot be cloned.',
    frame: "SecurityError: Failed to construct 'VideoFrame': VideoFrames can't be created from tainted sources.",
  })
})

test('an image fetched with crossorigin is CORS-checked on its final answer: clean when allowed, failed when not', async () => {
  using web = await page()
  web.run(FAKE)
  const cases: [number, string, string][] = [
    [1, 'https://img.example.com/open.png', 'anonymous'],
    [2, 'https://img.example.com/creds.png', 'use-credentials'],
    [3, 'https://img.example.com/closed.png', 'anonymous'],
    [4, 'https://img.example.com/closed.png', ''],
    [5, 'http://acde.local/away.png', 'anonymous'],
    [6, 'https://img.example.com/open.png', 'use-credentials'],
  ]
  for (const [id, url, cors] of cases) web.dom.loader!(id, url, 'image', cors)
  for (let i = 0; i < 50 && web.dom.loads.size < cases.length; i++) await web.wait(2)
  const outcome = (id: number) => [web.dom.loads.get(id) ? 'bytes' : 'failed', web.dom.opaqueLoads.has(id)]
  assert.deepEqual(cases.map(([id]) => outcome(id)), [
    ['bytes', false],
    ['bytes', false],
    ['failed', false],
    ['bytes', true],
    ['failed', false],
    ['failed', false],
  ], 'CORS-approved: clean; no ACAO: failed (Chrome fires error); no-cors: opaque; a redirect off-origin without ACAO: failed; credentials with ACAO *: failed (all as in Chrome)')
})

test('changing crossorigin on an image with a src fetches it again and fires that attempt\'s load or error; the same value does not', async () => {
  using web = await page('<!doctype html><html><body><img id=i src="https://img.example.com/held.png"></body></html>')
  web.run(`globalThis.i = document.getElementById('i'); globalThis.log = []
    for (const type of ['load', 'error']) i.addEventListener(type, () => log.push(type + ' ' + i.naturalWidth))`)
  const id = web.internals.idOf(web.run('i'))
  web.dom._imageDone(id, [16, 8, 1])
  web.frame()
  assert.deepEqual(web.json('log'), ['load 16'])
  web.run(`i.crossOrigin = 'anonymous'`)
  web.dom._imageDone(id, [0, 0, 2])
  web.frame()
  assert.deepEqual(web.json('log'), ['load 16', 'error 0'], 'the CORS attempt failed: error, and no image left')
  web.run(`i.crossOrigin = 'anonymous'; i.setAttribute('crossorigin', 'anonymous')`)
  const requests = web.host.frameRequests
  web.frame()
  assert.equal(web.host.frameRequests, requests, 'setting the value it has fetches nothing, so nothing waits for a load')
  web.run(`i.removeAttribute('crossorigin')`)
  web.dom._imageDone(id, [16, 8, 1])
  web.frame()
  assert.deepEqual(web.json('log'), ['load 16', 'error 0', 'load 16'], 'removing it fetches no-cors again')
})

test('a blob: image (createImageBitmap of a Blob decodes through one) is the page\'s own, clean in either CORS mode', async () => {
  using web = await page()
  const url = web.run<string>(`URL.createObjectURL(new Blob([new Uint8Array([1, 2, 3])], { type: 'image/png' }))`)
  web.dom.loader!(1, url, 'image', '')
  web.dom.loader!(2, url, 'image', 'anonymous')
  for (let i = 0; i < 50 && web.dom.loads.size < 2; i++) await web.wait(2)
  assert.deepEqual([1, 2].map((id) => [[...(web.dom.loads.get(id) ?? [])], web.dom.opaqueLoads.has(id)]), [[[1, 2, 3], false], [[1, 2, 3], false]])
})

test('an empty src ends the load in an error and removing src drops it, so nothing is left waiting (as in Chrome)', async () => {
  using web = await page()
  web.run(`globalThis.log = []
    globalThis.track = (name) => { const img = globalThis[name] = new Image(); for (const t of ['load', 'error']) img.addEventListener(t, () => log.push(name + ' ' + t)); return img }
    track('emptied').src = 'https://img.example.com/held.png'; emptied.src = ''
    track('removed').src = 'https://img.example.com/held.png'; removed.removeAttribute('src')`)
  web.endTask()
  for (let i = 0; i < 3; i++) web.frame()
  assert.deepEqual(web.json('log'), ['emptied error'])
  const requests = web.host.frameRequests
  web.frame()
  assert.equal(web.host.frameRequests, requests, 'no image is waited for any more, so no frame is asked for')
})
