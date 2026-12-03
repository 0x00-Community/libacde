import assert from 'node:assert/strict'
import { test } from 'node:test'
import { createWeb, type Web } from './harness.ts'

type Header = [string, string]
type HttpEvent = { type: 'head'; status: number; statusText: string; headers: Header[] } | { type: 'end' } | { type: 'error'; message: string }

interface Asked {
  id: number
  media: number
  request: number
  to: number | string
  path: string
  headers: Record<string, string>
  on: (event: HttpEvent) => void
}

interface Status {
  received: number
  length: number
  fetching: boolean
  waiting: boolean
  error: string | null
  spans: Float64Array
}

const LENGTH = 1_000_000

function setup(answer: (asked: Asked) => HttpEvent[] | null) {
  const asked: Asked[] = []
  const accepted: number[] = []
  const aborted: number[] = []
  const failed: [number, string][] = []
  const closed: number[] = []
  const whole: number[] = []
  const sounds: boolean[] = []
  const files: string[] = []
  const status = new Map<number, Status>()
  let next = 1
  let onRequest: ((kind: number, request: number, from: number) => void) | null = null
  let settle: { resolve: (info: object) => void; reject: (error: Error) => void } | null = null
  const transport = {
    port: 3000,
    request: () => 0,
    abort: (id: number) => void aborted.push(id),
    websocket: () => 0,
    send() {},
    close() {},
    mediaRequest(media: number, request: number, to: number | string, _method: string, path: string, headers: Header[], on: (event: HttpEvent) => void) {
      const id = next++
      const one = { id, media, request, to, path, headers: Object.fromEntries(headers.map(([n, v]) => [n.toLowerCase(), v])), on }
      asked.push(one)
      const events = answer(one)
      if (events) setTimeout(() => events.forEach((event) => on(event)), 1)
      return id
    },
    mediaAccept: (id: number) => (accepted.push(id), null),
  }
  const audio = {
    sampleRate: 48000,
    onEvent() {},
    videoTypes: ['video/mp4'],
    openMedia: (_media: number, bytes: Uint8Array | string) => (typeof bytes === 'string' ? null : Promise.reject(new Error('not here'))),
    openVideo(_media: number, _node: number, bytes: Uint8Array | string) {
      if (typeof bytes === 'string') {
        files.push(bytes)
        return null
      }
      whole.push(bytes.length)
      return Promise.resolve({ duration: 1, width: 64, height: 48, audio: 1 })
    },
    openRemote(media: number, _node: number, requests: (kind: number, request: number, from: number) => void, sound: boolean) {
      onRequest = requests
      sounds.push(sound)
      status.set(media, { received: 0, length: LENGTH, fetching: true, waiting: false, error: null, spans: new Float64Array() })
      setTimeout(() => requests(0, 0, 0), 1)
      return new Promise((resolve, reject) => (settle = { resolve, reject }))
    },
    remoteFailed: (_media: number, request: number, message: string) => void failed.push([request, message]),
    mediaStatus: (media: number) => status.get(media) ?? null,
    media() {},
    mediaTime: () => 0,
    closeMedia: (media: number) => void closed.push(media),
    present: () => 0,
    videoSize: () => [64, 48],
    clearVideo() {},
  }
  const w = createWeb({ audio: audio as never })
  w.context['__transport'] = transport
  w.run('__acdeDom.installBackendTransport(globalThis.__transport)')
  return {
    w,
    asked,
    accepted,
    aborted,
    failed,
    closed,
    whole,
    sounds,
    files,
    status,
    request: (kind: number, request: number, from: number) => onRequest!(kind, request, from),
    open: () => settle!.resolve({ duration: 100, width: 64, height: 48, audio: 1 }),
    refuse: (message: string) => settle!.reject(new Error(message)),
  }
}

const partial = (from: number): HttpEvent[] => [
  { type: 'head', status: 206, statusText: 'Partial Content', headers: [['content-range', `bytes ${from}-${LENGTH - 1}/${LENGTH}`], ['content-type', 'video/mp4']] },
]

const EVENTS = ['loadstart', 'progress', 'suspend', 'loadedmetadata', 'canplay', 'waiting', 'playing', 'error', 'stalled']

function video(w: Web, src: string): void {
  w.run(`
    globalThis.log = []
    globalThis.v = document.createElement('video')
    for (const type of ${JSON.stringify(EVENTS)}) v.addEventListener(type, () => log.push(type))
    v.src = ${JSON.stringify(src)}
  `)
}

test("a backend video streams: each read is a ranged request through fetch's path, its body stays native", async () => {
  const s = setup((asked) => partial(Number(/bytes=(\d+)-/.exec(asked.headers['range'] ?? '')?.[1] ?? 0)))
  s.w.run(`document.cookie = 'sid=7; path=/'`)
  video(s.w, '/films/long.mp4?Static=true')
  await s.w.wait(30)
  assert.equal(s.asked.length, 1)
  const [first] = s.asked
  assert.deepEqual([first!.to, first!.path, first!.headers['range'], first!.headers['host'], first!.headers['cookie']], [3000, '/films/long.mp4?Static=true', 'bytes=0-', 'localhost', 'sid=7'])
  assert.deepEqual(s.accepted, [first!.id], 'the head goes to the source')
  s.request(0, 1, 800_000)
  await s.w.wait(30)
  assert.deepEqual([s.asked[1]!.request, s.asked[1]!.headers['range']], [1, 'bytes=800000-'])
  s.request(1, 1, 0)
  assert.deepEqual(s.aborted, [s.asked[1]!.id], 'the source cancels the read it no longer needs')
  s.open()
  await s.w.wait(5)
  assert.deepEqual(s.w.json('[v.readyState, v.networkState, v.duration]'), [4, 2, 100])
  s.w.run(`v.src = ''`)
  assert.ok(s.closed.length === 1, 'a new src closes the source')
  s.w.close()
})

test('a cross-origin video is a CORS request without a preflight; a refused answer fails the read, not the source', async () => {
  const s = setup((asked) => {
    if (asked.path !== '' || typeof asked.to !== 'string') return null
    const cors: Header[] = asked.to.includes('open.example') ? [['access-control-allow-origin', '*']] : []
    return [{ type: 'head', status: 206, statusText: 'Partial Content', headers: [...cors, ['content-range', `bytes 0-9/${LENGTH}`]] }]
  })
  video(s.w, 'https://open.example/a.mp4')
  await s.w.wait(30)
  assert.equal(s.asked.length, 1, 'Range is safelisted: no OPTIONS first')
  assert.deepEqual([s.asked[0]!.to, s.asked[0]!.headers['origin'], s.asked[0]!.headers['range']], ['https://open.example/a.mp4', 'http://acde.local', 'bytes=0-'])
  assert.deepEqual(s.accepted, [s.asked[0]!.id])
  s.w.close()
  const t = setup((asked) => (typeof asked.to === 'string' ? [{ type: 'head', status: 206, statusText: '', headers: [['content-range', `bytes 0-9/${LENGTH}`]] }] : null))
  video(t.w, 'https://closed.example/a.mp4')
  await t.w.wait(30)
  assert.deepEqual(t.accepted, [], 'a response without CORS never reaches the source')
  assert.equal(t.failed.length, 1)
  assert.match(t.failed[0]![1], /^CORS:/)
  t.w.close()
})

test('a redirect is followed and only the final answer is accepted; an HTTP error fails the read', async () => {
  const s = setup((asked) =>
    asked.path === '/old.mp4'
      ? [{ type: 'head', status: 302, statusText: 'Found', headers: [['location', '/new.mp4']] }]
      : asked.path === '/new.mp4'
        ? partial(0)
        : [{ type: 'head', status: 404, statusText: 'Not Found', headers: [] }],
  )
  video(s.w, '/old.mp4')
  await s.w.wait(20)
  assert.deepEqual(s.asked.map((a) => a.path), ['/old.mp4', '/new.mp4'])
  assert.deepEqual(s.accepted, [s.asked[1]!.id])
  assert.ok(s.aborted.includes(s.asked[0]!.id), 'the redirect answer is dropped')
  s.w.close()
  const t = setup(() => [{ type: 'head', status: 404, statusText: 'Not Found', headers: [] }])
  video(t.w, '/missing.mp4')
  await t.w.wait(30)
  assert.deepEqual(t.failed, [[0, 'HTTP 404']])
  t.status.get([...t.status.keys()][0]!)!.error = 'HTTP 404'
  t.refuse('HTTP 404')
  await t.w.wait(5)
  assert.deepEqual(t.w.json('[v.error.code, v.networkState, log]'), [2, 3, ['loadstart', 'error']])
  t.w.close()
})

test('a server without ranges answers 200: the head still goes to the source, which decides', async () => {
  const s = setup(() => [{ type: 'head', status: 200, statusText: 'OK', headers: [['content-length', String(LENGTH)]] }])
  video(s.w, '/plain.mp4')
  await s.w.wait(30)
  assert.deepEqual(s.accepted, [s.asked[0]!.id])
  assert.deepEqual(s.failed, [])
  s.w.close()
})

test('progress, suspend, buffered, waiting and recovery follow the native source', async () => {
  const s = setup((asked) => partial(0).concat(asked.request === 0 ? [] : []))
  video(s.w, '/films/long.mp4')
  await s.w.wait(30)
  const media = [...s.status.keys()][0]!
  const status = s.status.get(media)!
  status.received = 200_000
  status.spans = new Float64Array([0, 200_000])
  s.open()
  await s.w.wait(400)
  assert.ok(s.w.json<string[]>('log').includes('progress'), String(s.w.json('log')))
  assert.equal(s.w.json('v.networkState'), 2)
  const buffered = s.w.json<number[][]>('Array.from({ length: v.buffered.length }, (_, i) => [v.buffered.start(i), v.buffered.end(i)])')
  assert.deepEqual(buffered, [[0, 20]])
  status.spans = new Float64Array([0, 200_000, 500_000, 600_000])
  assert.deepEqual(s.w.json('Array.from({ length: v.buffered.length }, (_, i) => [v.buffered.start(i), v.buffered.end(i)])'), [[0, 20], [50, 60]])
  assert.equal(s.w.json('(() => { try { v.buffered.start(2) } catch (e) { return e.name } })()'), 'IndexSizeError')
  assert.deepEqual(s.w.json('[v.seekable.length, v.seekable.start(0), v.seekable.end(0)]'), [1, 0, 100])
  status.fetching = false
  await s.w.wait(300)
  assert.equal(s.w.json('v.networkState'), 1)
  assert.ok(s.w.json<string[]>('log').includes('suspend'))
  s.w.run('v.play()')
  status.waiting = true
  await s.w.wait(300)
  assert.equal(s.w.json('v.readyState'), 2)
  status.waiting = false
  await s.w.wait(300)
  const log = s.w.json<string[]>('log')
  assert.equal(s.w.json('v.readyState'), 4)
  assert.ok(log.indexOf('waiting') >= 0 && log.lastIndexOf('playing') > log.indexOf('waiting'), String(log))
  status.error = 'connection reset'
  await s.w.wait(300)
  assert.deepEqual(s.w.json('[v.error.code, v.error.message]'), [2, 'connection reset'])
  s.w.close()
})

test('a route the devtools mock still loads the whole answer, as before', async () => {
  const s = setup(() => partial(0))
  s.w.run(`__acdeDom.observe({ route: () => ({ status: 200, statusText: 'OK', headers: [], body: new Uint8Array([0x52, 0x49]) }) })`)
  video(s.w, '/films/long.mp4')
  await s.w.wait(30)
  assert.deepEqual([s.asked.length, s.whole], [0, [2]])
  assert.equal(s.w.json('v.readyState'), 4)
  s.w.close()
})

test('an <audio> from the backend streams the same way, decoded off the mixer', async () => {
  const s = setup((asked) => partial(Number(/bytes=(\d+)-/.exec(asked.headers['range'] ?? '')?.[1] ?? 0)))
  s.w.run(`globalThis.a = new Audio('/books/long.mp3')`)
  await s.w.wait(30)
  assert.deepEqual(s.sounds, [true], 'the source is opened for sound only')
  assert.deepEqual([s.asked[0]!.path, s.asked[0]!.headers['range']], ['/books/long.mp3', 'bytes=0-'])
  s.open()
  await s.w.wait(5)
  assert.deepEqual(s.w.json('[a.readyState, a.networkState, a.duration]'), [4, 2, 100])
  s.w.close()
  const v = setup((asked) => partial(0))
  video(v.w, '/films/long.mp4')
  await v.w.wait(30)
  assert.deepEqual(v.sounds, [false])
  v.w.close()
})

test('a cross-origin video without CORS never opens, even through a same-origin redirect, so drawImage has nothing to draw', async () => {
  for (const src of ['https://closed.example/a.mp4', '/hop.mp4']) {
    const s = setup((asked) =>
      asked.path === '/hop.mp4'
        ? [{ type: 'head', status: 302, statusText: 'Found', headers: [['location', 'https://closed.example/a.mp4']] }]
        : [{ type: 'head', status: 206, statusText: '', headers: [['content-range', `bytes 0-9/${LENGTH}`]] }],
    )
    video(s.w, src)
    await s.w.wait(20)
    assert.deepEqual(s.accepted, [], `${src}: no answer reaches the source`)
    assert.match(s.failed[0]?.[1] ?? '', /^CORS:/, src)
    const media = [...s.status.keys()][0]!
    s.status.get(media)!.error = s.failed[0]![1]
    s.refuse(s.failed[0]![1])
    await s.w.wait(5)
    s.w.run(`globalThis.c = document.createElement('canvas'); document.body.append(c); c.getContext('2d').drawImage(v, 0, 0)`)
    const canvas = s.w.internals.idOf(s.w.run('c'))
    s.w.endTask()
    const drawn = (s.w.dom.canvasCommands.get(canvas) ?? []).flatMap((c) => [...c]).includes(45)
    assert.deepEqual([s.w.json('v.error.code'), s.w.json('v.readyState'), drawn], [2, 0, false], src)
    s.w.close()
  }
})

test('only a URL of the page origin is opened as a package file; another origin goes through CORS', async () => {
  const s = setup(() => null)
  video(s.w, '/films/own.mp4')
  await s.w.wait(5)
  video(s.w, 'http://other.example/films/far.mp4')
  await s.w.wait(5)
  assert.deepEqual(s.files, ['http://acde.local/films/own.mp4'])
  s.w.close()
})
