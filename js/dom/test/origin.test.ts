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
        on({ type: 'head', status: 200, statusText: 'OK', headers: [['content-type', 'image/png']] })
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

test('a canvas that draws a cross-origin image is tainted: its pixels cannot be read back', async () => {
  using web = await page()
  canvas(web)
  web.run(`globalThis.own = new Image(); own.src = '/media/own.png'; globalThis.data = new Image(); data.src = 'data:image/png;base64,AAAA'`)
  web.run(`ctx.drawImage(own, 0, 0); ctx.drawImage(data, 0, 0)`)
  assert.deepEqual(web.json(READS), CLEAN, 'same-origin and data: images keep the canvas clean')
  web.run(`globalThis.far = new Image(); far.src = 'https://img.example.com/a.png'; ctx.drawImage(far, 0, 0)`)
  assert.deepEqual(web.json(READS), TAINTED)
  web.run(`globalThis.set = new Image(); set.srcset = '/media/a.png 1x, https://img.example.com/b.png 2x'`)
  canvas(web)
  web.run(`ctx.drawImage(set, 0, 0)`)
  assert.deepEqual(web.json(READS), TAINTED, 'a srcset with a cross-origin candidate taints too')
})

test('an image of the page origin that was redirected to another origin taints', async () => {
  using web = await page()
  web.run(FAKE)
  web.dom.loader!(1, 'http://acde.local/away.png', 'image', '')
  web.dom.loader!(2, 'http://acde.local/here.png', 'image', '')
  for (let i = 0; i < 50 && web.dom.loads.size < 2; i++) await web.wait(2)
  canvas(web)
  web.run(`globalThis.here = new Image(); here.src = '/here.png'; ctx.drawImage(here, 0, 0)`)
  assert.deepEqual(web.json(READS), CLEAN)
  web.run(`globalThis.away = new Image(); away.src = '/away.png'; ctx.drawImage(away, 0, 0)`)
  assert.deepEqual(web.json(READS), TAINTED)
})

test('taint travels: patterns, other canvases, ImageBitmaps, VideoFrames, OffscreenCanvas, cloning', async () => {
  using web = await page()
  web.run(`
    globalThis.far = new Image(); far.src = 'https://img.example.com/a.png'
    globalThis.dirty = document.createElement('canvas'); dirty.getContext('2d').drawImage(far, 0, 0)
  `)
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
