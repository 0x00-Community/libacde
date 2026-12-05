import assert from 'node:assert/strict'
import { test } from 'node:test'
import vm from 'node:vm'
import { bundle, createWeb } from './harness.ts'
import { MockHost } from './mock/host.ts'

function fakeWorkers() {
  const calls: { name: string; args: unknown[] }[] = []
  let emit: ((id: number, kind: string, payload: unknown) => void) | null = null
  const record = (name: string) => (...args: unknown[]) => void calls.push({ name, args })
  const native = {
    spawn: record('spawn'),
    load: record('load'),
    post: record('post'),
    terminate: record('terminate'),
    frame: record('frame'),
    onEvent(fn: typeof emit) {
      emit = fn
    },
  }
  return { native, calls, named: (name: string) => calls.filter((c) => c.name === name).map((c) => c.args), emit: (id: number, kind: string, payload?: unknown) => emit!(id, kind, payload) }
}

const SCRIPT = 'data:text/javascript,onmessage%3D()%3D%3E0'

test('Worker: checks its options and URL, then loads its script into the worker it spawned', async () => {
  const workers = fakeWorkers()
  const w = createWeb({ workers: workers.native as never })
  const errors = w.json<string[]>(`(() => {
    const errors = []
    for (const make of [
      () => new Worker('a.js', { type: 'bogus' }),
      () => new Worker('https://example.com/a.js'),
      () => new Worker('http://[bad'),
      () => new Worker(),
    ]) { try { make(); errors.push('none') } catch (e) { errors.push(e.name) } }
    globalThis.worker = new Worker('${SCRIPT}', { name: 'n1' })
    worker.postMessage('early')
    return errors
  })()`)
  assert.deepEqual(errors, ['TypeError', 'SecurityError', 'SyntaxError', 'TypeError'])
  const [[id, name]] = workers.named('spawn') as [[number, string]]
  assert.equal(name, 'n1')
  assert.deepEqual(JSON.parse(JSON.stringify(workers.named('post'))), [[id, 'early', []]], 'a message posted before the script loads goes to the worker at once; the worker holds it')
  await w.wait(5)
  const [[loadId, url, source, module, env]] = workers.named('load') as [[number, string, string, boolean, string]]
  assert.deepEqual([loadId, url, source, module], [id, SCRIPT, 'onmessage=()=>0', false])
  assert.equal(JSON.parse(env).name, 'n1')
  w.close()
})

test('Worker: messages, errors and the end of the worker reach the Worker object', async () => {
  const workers = fakeWorkers()
  const w = createWeb({ workers: workers.native as never })
  w.run(`
    globalThis.log = []
    globalThis.worker = new Worker('${SCRIPT}')
    worker.onmessage = (e) => log.push('message ' + JSON.stringify(e.data))
    worker.onmessageerror = (e) => log.push('messageerror ' + e.constructor.name)
    worker.addEventListener('error', (e) => { log.push('error ' + [e.constructor.name, e.message, e.filename, e.lineno, e.colno].join(' ')); e.preventDefault() })
  `)
  const [[id]] = workers.named('spawn') as [[number]]
  workers.emit(id, 'message', { a: 1 })
  workers.emit(id, 'messageerror')
  workers.emit(id, 'error', { message: 'Uncaught Error: x', filename: 'blob:a', lineno: 3, colno: 9 })
  workers.emit(id, 'exit')
  workers.emit(id, 'message', 'after exit')
  assert.deepEqual(w.json('log'), ['message {"a":1}', 'messageerror MessageEvent', 'error ErrorEvent Uncaught Error: x blob:a 3 9'])
  const transfer = w.run<string>(`(() => { const c = new MessageChannel(); try { worker.postMessage(1, [c.port1]); return 'none' } catch (e) { return e.name } })()`)
  assert.equal(transfer, 'DataCloneError')
  w.close()
})

test('Worker: terminate ends it once, drops what comes after, and a script that cannot load fires error', async () => {
  const workers = fakeWorkers()
  const w = createWeb({ workers: workers.native as never })
  w.run(`
    globalThis.log = []
    globalThis.a = new Worker('${SCRIPT}')
    a.onmessage = () => log.push('a message')
    a.terminate(); a.terminate()
    a.postMessage('dropped')
    globalThis.b = new Worker('missing.js')
    b.onerror = (e) => log.push('b ' + e.constructor.name)
  `)
  const [[a], [b]] = workers.named('spawn') as [[number], [number]]
  workers.emit(a, 'message', 1)
  await w.wait(5)
  assert.deepEqual(w.json('log'), ['b Event'])
  assert.deepEqual(workers.named('terminate'), [[a], [b]], 'the worker whose script failed is let go too')
  assert.deepEqual(workers.named('post'), [])
  assert.deepEqual(workers.named('load').map((c) => c[0]), [], 'neither ever got a script')
  w.close()
})

test('Worker: a worker asking for an animation frame gets the page frames, none while the page is hidden', async () => {
  const workers = fakeWorkers()
  const w = createWeb({ workers: workers.native as never })
  w.run(`globalThis.worker = new Worker('${SCRIPT}')`)
  const [[id]] = workers.named('spawn') as [[number]]
  workers.emit(id, 'animationframe')
  w.internals.frame(16)
  const framed = () => workers.named('frame').map((c) => c[0])
  assert.deepEqual(framed(), [id])
  w.internals.frame(32)
  assert.deepEqual(framed(), [id], 'one frame for each request')
  workers.emit(id, 'animationframe')
  w.internals.setVisible(false)
  w.internals.frame(48)
  assert.deepEqual(framed(), [id], 'no frame while hidden')
  const asked = w.host.frameRequests
  w.internals.setVisible(true)
  assert.ok(w.host.frameRequests > asked, 'showing the page asks for a frame for the waiting worker')
  w.internals.frame(64)
  assert.deepEqual(framed(), [id, id], 'the waiting worker gets the first frame once shown')
  w.close()
})

test('Worker: a script URL of an aliased app scheme loads from the page origin, and the worker gets the page\'s aliases', async () => {
  const workers = fakeWorkers()
  const w = createWeb({ workers: workers.native as never })
  w.host.assets.set('/served/w.js', 'onmessage = () => 0')
  w.host.addUrlAlias('app-file://', 'http://acde.local/served/')
  w.run(`globalThis.worker = new Worker('app-file://w.js')`)
  await w.wait(20)
  const [[, url, , , env]] = workers.named('load') as [[number, string, string, boolean, string]]
  assert.equal(url, 'http://acde.local/served/w.js')
  assert.deepEqual(JSON.parse(env).aliases, [['app-file://', 'http://acde.local/served/']])
})

const PAGE_BACKEND = `__acdeDom.installBackendTransport({
  port: 3000, request() { throw new Error('async') }, requestSync() { throw new Error('page sync') },
  abort() {}, websocket() { return 0 }, send() {}, close() {},
})`

function workerScope(load: [number, string, string, boolean, string], assets: Record<string, string> = {}) {
  const host = new MockHost()
  for (const [path, text] of Object.entries(assets)) host.assets.set(path, text)
  const context = vm.createContext({})
  host.context = context
  vm.runInContext(bundle('src/worker/index.ts', '__acdeWorker'), context, { filename: 'acde-worker.js' })
  const asked: [number | string, string, string][] = []
  const errors: string[] = []
  let deliver: ((kind: string, payload: unknown) => void) | null = null
  const backend = {
    request() { throw new Error('asynchronous request not expected') },
    requestSync(to: number | string, method: string, path: string) {
      asked.push([to, method, path])
      if (to !== 3000) return [{ type: 'error', message: 'Failed resolving hostname' }]
      const body = new TextEncoder().encode(`served.push(${JSON.stringify(path)})`)
      return [{ type: 'head', status: 200, statusText: 'OK', headers: [['content-type', 'text/javascript']] }, { type: 'chunk', data: body }, { type: 'end' }]
    },
    abort() {}, websocket() { return 0 }, send() {}, close() {},
  }
  const worker = { post() {}, onEvent: (fn: typeof deliver) => void (deliver = fn), close() {}, error: (message: string) => void errors.push(message), wantFrame() {} }
  context['__args'] = [host, { worker, backend, offscreen: {}, webgl: { onLost() {} } }]
  vm.runInContext('globalThis.served = []; __acdeWorker.installWorkerScope(globalThis, ...globalThis.__args); delete globalThis.__args', context)
  const [, url, source, module, env] = load
  deliver!('load', { url, source, module, env })
  return { asked, errors, json: <T>(code: string) => JSON.parse(vm.runInContext(`JSON.stringify(${code})`, context) as string) as T, close: () => host.dispose() }
}

async function spawned(page: string, script: string, schemes: [string, boolean][] = []): Promise<[number, string, string, boolean, string]> {
  const workers = fakeWorkers()
  const w = createWeb({ workers: workers.native as never, url: page, schemes })
  try {
    w.run(PAGE_BACKEND)
    w.run(`globalThis.worker = new Worker(${script})`)
    await w.wait(5)
    return (workers.named('load') as [number, string, string, boolean, string][])[0]!
  } finally {
    w.close()
  }
}

test('Worker: a blob: worker a page made has the page\'s origin and imports the app\'s scripts from its files and backend', async () => {
  const blob = `URL.createObjectURL(new Blob([
    'importScripts("http://acde.local/local.js", "http://acde.local/monaco/ts.worker.js?v=1")'
  ], { type: 'application/javascript' }))`
  const load = await spawned('http://acde.local/builder/page', blob)
  assert.match(load[1], /^blob:http:\/\/acde\.local\//)
  assert.equal(JSON.parse(load[4]).origin, 'http://acde.local')
  const scope = workerScope(load, { '/local.js': 'served.push("asset")' })
  try {
    assert.deepEqual(scope.errors, [])
    assert.deepEqual(scope.json('served'), ['asset', '/monaco/ts.worker.js?v=1'])
    assert.deepEqual(scope.asked, [[3000, 'GET', '/monaco/ts.worker.js?v=1']])
    assert.deepEqual(scope.json('[location.href.startsWith("blob:http://acde.local/"), (() => { try { importScripts("rel.js") } catch (e) { return e.name } })()]'), [true, 'SyntaxError'],
      'a relative URL has no base in a blob: worker, as in browsers')
  } finally {
    scope.close()
  }
})

test('Worker: a data: worker has an opaque origin and does not reach the app\'s files or backend', async () => {
  const load = await spawned('http://acde.local/', `'data:text/javascript,' + encodeURIComponent('try { importScripts("http://acde.local/local.js") } catch (e) { served.push(e.name) }')`)
  assert.equal(JSON.parse(load[4]).origin, 'null')
  const scope = workerScope(load, { '/local.js': 'served.push("asset")' })
  try {
    assert.deepEqual(scope.json('served'), ['NetworkError'])
    assert.ok(scope.asked.every(([to]) => to !== 3000), 'not sent to the app\'s backend')
  } finally {
    scope.close()
  }
})

test('Worker: a blob: worker an app scheme\'s document made has that origin and imports the app\'s scheme URLs from its backend', async () => {
  const blob = `URL.createObjectURL(new Blob(['importScripts("app://obsidian.md/monaco/ts.worker.js")'], { type: 'application/javascript' }))`
  const load = await spawned('app://obsidian.md/index.html', blob, [['app', true]])
  assert.match(load[1], /^blob:app:\/\/obsidian\.md\//)
  assert.equal(JSON.parse(load[4]).origin, 'app://obsidian.md')
  const scope = workerScope(load)
  try {
    assert.deepEqual(scope.errors, [])
    assert.deepEqual(scope.json('served'), ['app://obsidian.md/monaco/ts.worker.js'])
    assert.deepEqual(scope.asked, [[3000, 'GET', 'app://obsidian.md/monaco/ts.worker.js']])
  } finally {
    scope.close()
  }
})
