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

test('a blob: worker takes its creator\'s origin, not its URL\'s: importScripts of the app\'s assets loads them', async () => {
  const host = new MockHost()
  const context = vm.createContext({})
  host.context = context
  host.assets.set('/lib.js', 'globalThis.loaded = "lib"')
  vm.runInContext(bundle('src/worker/index.ts', '__acdeWorker'), context)
  const quiet = () => {}
  const natives = { worker: { post: quiet, onEvent: quiet, close: quiet, error: quiet, wantFrame: quiet }, offscreen: {}, webgl: { onLost: quiet } }
  Object.assign(context, { __host: host, __natives: natives })
  type Scope = { load(env: object, source: string): Promise<void> }
  const scope = vm.runInContext('__acdeWorker.installWorkerScope(globalThis, __host, __natives)', context) as Scope
  const env = {
    url: 'blob:null/0a1b', name: '', origin: 'http://acde.local', userAgent: '', platform: '', language: 'en-US', languages: ['en-US'],
    hardwareConcurrency: 4, backendPort: null, module: false,
  }
  await scope.load(env, 'importScripts("http://acde.local/lib.js")')
  assert.equal(vm.runInContext('globalThis.loaded', context), 'lib')
  assert.deepEqual(host.errors, [])
  host.dispose()
})
