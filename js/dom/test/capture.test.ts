import assert from 'node:assert/strict'
import { test } from 'node:test'
import { createWeb, type Web } from './harness.ts'

type Call = unknown[]

const DEVICES = [
  { deviceId: 'mic1', kind: 'audioinput', label: 'Mic', groupId: 'g1', facingMode: null, modes: [], channelCount: 1 },
  { deviceId: 'cam1', kind: 'videoinput', label: 'Front', groupId: 'g1', facingMode: 'user', modes: [[1280, 720, 30], [640, 480, 30], [320, 240, 15]], channelCount: 0 },
  { deviceId: 'cam2', kind: 'videoinput', label: 'Back', groupId: 'g2', facingMode: 'environment', modes: [[1920, 1080, 60]], channelCount: 0 },
]

function fakeCapture(state: { camera: string; microphone: string } = { camera: 'granted', microphone: 'granted' }) {
  const calls: Call[] = []
  let onEnded: ((source: number, reason: string) => void) | null = null
  let next = 1
  const native = {
    devices(full: boolean) {
      calls.push(['devices', full])
      const shown = full ? DEVICES : DEVICES.map((d) => (state[d.kind === 'audioinput' ? 'microphone' : 'camera'] === 'granted' ? d : { ...d, deviceId: '', label: '', groupId: '' }))
      return Promise.resolve(shown)
    },
    permission: (kind: 'camera' | 'microphone') => state[kind],
    open(kind: string, deviceId: string, width: number, height: number, frameRate: number) {
      calls.push(['open', kind, deviceId, width, height, frameRate])
      const device = DEVICES.find((d) => d.deviceId === deviceId)
      if (!device) return Promise.reject(new Error('NotFoundError: gone'))
      if (state[kind === 'audioinput' ? 'microphone' : 'camera'] === 'prompt') state[kind === 'audioinput' ? 'microphone' : 'camera'] = 'granted'
      return Promise.resolve({ ...device, source: next++, width, height, frameRate })
    },
    close: (source: number) => calls.push(['close', source]),
    onEnded: (fn: (source: number, reason: string) => void) => (onEnded = fn),
  }
  return { native, calls, end: (source: number) => onEnded?.(source, 'unplugged'), named: (name: string) => calls.filter((c) => c[0] === name).map((c) => c.slice(1)) }
}

function fakeAudio() {
  const calls: Call[] = []
  const answers: Record<string, unknown> = {
    sampleRate: 48000,
    videoTypes: [],
    openStream: () => ({ duration: Infinity, width: 640, height: 480, audio: 1 }),
    mediaTime: () => 0,
    time: () => 0,
    paramValue: () => 0,
    videoSource: () => 77,
  }
  const native = new Proxy({}, {
    get: (_target, name: string) => {
      const answer = answers[name]
      if (answer !== undefined && typeof answer !== 'function') return answer
      return (...args: unknown[]) => {
        calls.push([name, ...args])
        return typeof answer === 'function' ? (answer as (...a: unknown[]) => unknown)(...args) : undefined
      }
    },
  })
  return { native, calls, named: (name: string) => calls.filter((c) => c[0] === name).map((c) => c.slice(1)) }
}

function setup(state?: { camera: string; microphone: string }): { web: Web; capture: ReturnType<typeof fakeCapture>; audio: ReturnType<typeof fakeAudio> } {
  const capture = fakeCapture(state)
  const audio = fakeAudio()
  return { web: createWeb({ capture: capture.native as never, audio: audio.native as never }), capture, audio }
}

const gum = (w: Web, constraints: string) => w.run<Promise<unknown>>(`navigator.mediaDevices.getUserMedia(${constraints}).then((s) => { globalThis.stream = s; return 'ok' }, (e) => e.name + (e.constraint ? ':' + e.constraint : ''))`)

test('getUserMedia needs audio or video, and is refused without the capability', async () => {
  const { web: w } = setup()
  assert.equal(await w.run<Promise<string>>('navigator.mediaDevices.getUserMedia({}).catch((e) => e.name)'), 'TypeError')
  assert.equal(await w.run<Promise<string>>('navigator.mediaDevices.getUserMedia().catch((e) => e.name)'), 'TypeError')
  w.close()
  const bare = createWeb()
  assert.equal(await bare.run<Promise<string>>('navigator.mediaDevices.getUserMedia({ video: true }).catch((e) => e.name)'), 'NotAllowedError')
  assert.equal(await bare.run<Promise<string>>('navigator.permissions.query({ name: "camera" }).then((s) => s.state)'), 'denied')
  bare.close()
})

test("constraints pick the device and mode the spec's fitness distance prefers", async () => {
  const cases: [string, unknown[]][] = [
    ['{ video: true }', ['videoinput', 'cam1', 1280, 720, 30]],
    ['{ video: { width: 640 } }', ['videoinput', 'cam1', 640, 480, 30]],
    ['{ video: { width: { exact: 1920 } } }', ['videoinput', 'cam2', 1920, 1080, 60]],
    ['{ video: { facingMode: "environment" } }', ['videoinput', 'cam2', 1920, 1080, 60]],
    ['{ video: { deviceId: { exact: "cam1" }, frameRate: { max: 20 } } }', ['videoinput', 'cam1', 320, 240, 15]],
    ['{ video: { advanced: [{ width: 320 }] } }', ['videoinput', 'cam1', 320, 240, 15]],
    ['{ video: { aspectRatio: 4 / 3, height: { ideal: 1000 } } }', ['videoinput', 'cam2', 1920, 1080, 60]],
    ['{ video: { aspectRatio: { exact: 4 / 3 }, height: { ideal: 1000 } } }', ['videoinput', 'cam1', 640, 480, 30]],
    ['{ audio: true }', ['audioinput', 'mic1', 0, 0, 0]],
  ]
  for (const [constraints, open] of cases) {
    const { web: w, capture } = setup()
    assert.equal(await gum(w, constraints), 'ok', constraints)
    assert.deepEqual(capture.named('open'), [open], constraints)
    assert.deepEqual(capture.named('devices'), [[true]])
    w.close()
  }
  const { web: w, capture } = setup()
  assert.equal(await gum(w, '{ video: { width: { min: 4000 } } }'), 'OverconstrainedError:width')
  assert.equal(await gum(w, '{ video: { facingMode: { exact: "left" } } }'), 'OverconstrainedError:facingMode')
  assert.equal(await gum(w, '{ audio: { echoCancellation: { exact: true } } }'), 'OverconstrainedError:echoCancellation')
  assert.equal(await gum(w, '{ video: { width: 640, unknownThing: { exact: 5 } } }'), 'ok')
  assert.equal(capture.named('open').length, 1)
  w.close()
})

test('a track: its settings, capabilities and constraints; clones share the device until the last stops', async () => {
  const { web: w, capture } = setup()
  assert.equal(await gum(w, '{ audio: true, video: { width: 640 } }'), 'ok')
  const info = w.json<Record<string, unknown>>(`(() => {
    const [audio] = stream.getAudioTracks(), [video] = stream.getVideoTracks()
    globalThis.video = video
    return {
      tracks: stream.getTracks().map((t) => t.kind), active: stream.active, label: video.label, state: video.readyState,
      settings: video.getSettings(), constraints: video.getConstraints(), caps: video.getCapabilities(),
      audio: audio.getSettings(), byId: stream.getTrackById(video.id) === video, idLength: stream.id.length,
    }
  })()`)
  assert.deepEqual(info['tracks'], ['audio', 'video'])
  assert.equal(info['active'], true)
  assert.equal(info['label'], 'Front')
  assert.deepEqual(info['settings'], { deviceId: 'cam1', groupId: 'g1', width: 640, height: 480, frameRate: 30, aspectRatio: 640 / 480, resizeMode: 'none', facingMode: 'user' })
  assert.deepEqual(info['constraints'], { width: 640 })
  assert.deepEqual((info['caps'] as Record<string, unknown>)['width'], { min: 320, max: 1280 })
  assert.equal((info['audio'] as Record<string, unknown>)['sampleRate'], 48000)
  assert.equal(info['byId'], true)
  assert.equal(info['idLength'], 36)
  w.run('globalThis.twin = video.clone(); video.stop()')
  assert.equal(w.run('video.readyState'), 'ended')
  assert.equal(w.run('twin.readyState'), 'live')
  assert.deepEqual(capture.named('close'), [])
  w.run('twin.stop()')
  assert.deepEqual(capture.named('close'), [[2]])
  assert.equal(w.run('stream.active'), true)
  w.run('stream.getAudioTracks()[0].stop()')
  assert.equal(w.run('stream.active'), false)
  w.close()
})

test('a device that goes away ends its tracks with an ended event', async () => {
  const { web: w, capture } = setup()
  assert.equal(await gum(w, '{ video: true }'), 'ok')
  w.run('globalThis.ended = []; const [t] = stream.getVideoTracks(); t.onended = () => ended.push(t.readyState); globalThis.copy = t.clone(); copy.addEventListener("ended", () => ended.push("copy"))')
  capture.end(1)
  assert.deepEqual(w.json('ended'), ['ended', 'copy'])
  assert.deepEqual(capture.named('close'), [[1]])
  w.close()
})

test('applyConstraints reopens the device in the new mode, or rejects what it cannot meet', async () => {
  const { web: w, capture } = setup()
  assert.equal(await gum(w, '{ video: { width: 640 } }'), 'ok')
  assert.equal(await w.run<Promise<string>>('stream.getVideoTracks()[0].applyConstraints({ width: { exact: 9999 } }).then(() => "ok", (e) => e.name + ":" + e.constraint)'), 'OverconstrainedError:width')
  assert.equal(await w.run<Promise<string>>('stream.getVideoTracks()[0].applyConstraints({ width: 320 }).then(() => "ok", (e) => e.name)'), 'ok')
  assert.deepEqual(capture.named('open').at(-1), ['videoinput', 'cam1', 320, 240, 15])
  assert.deepEqual(capture.named('close'), [[1]])
  assert.deepEqual(w.json('[stream.getVideoTracks()[0].getSettings().width, stream.getVideoTracks()[0].getConstraints()]'), [320, { width: 320 }])
  assert.equal(await w.run<Promise<string>>('stream.getVideoTracks()[0].applyConstraints({ height: 240 }).then(() => "ok")'), 'ok')
  assert.equal(capture.named('open').length, 2)
  w.close()
})

test('permissions: denied refuses at once; a prompt answered turns the status to granted with a change event', async () => {
  const denied = setup({ camera: 'denied', microphone: 'granted' })
  assert.equal(await gum(denied.web, '{ video: true }'), 'NotAllowedError')
  assert.deepEqual(denied.capture.named('open'), [])
  denied.web.close()
  const { web: w } = setup({ camera: 'prompt', microphone: 'granted' })
  await w.run<Promise<unknown>>('navigator.permissions.query({ name: "camera" }).then((s) => { globalThis.perm = s; globalThis.changes = []; s.onchange = () => changes.push(s.state) })')
  assert.equal(w.run('perm.state'), 'prompt')
  assert.equal(w.run('perm.name'), 'camera')
  assert.equal(await gum(w, '{ video: true }'), 'ok')
  assert.deepEqual(w.json('changes'), ['granted'])
  assert.equal(await w.run<Promise<string>>('navigator.permissions.query({ name: "nonsense" }).catch((e) => e.name)'), 'TypeError')
  assert.equal(await w.run<Promise<string>>('navigator.permissions.query({ name: "geolocation" }).then((s) => s.state)'), 'denied')
  assert.equal(w.run('Object.prototype.toString.call(perm)'), '[object PermissionStatus]')
  w.close()
})

type Name = 'camera' | 'microphone'

function asking(state: { camera: string; microphone: string }) {
  const capture = fakeCapture(state)
  const asked: Name[] = []
  const waiting = new Map<Name, (allowed: boolean) => void>()
  let changed: (() => void) | null = null
  const decide = (kind: Name, allowed: boolean) => {
    state[kind] = allowed ? 'granted' : 'denied'
    changed?.()
  }
  const native = {
    ...capture.native,
    request(kind: Name) {
      if (state[kind] !== 'prompt') return Promise.resolve(state[kind] === 'granted')
      asked.push(kind)
      return new Promise<boolean>((resolve) => waiting.set(kind, resolve)).then((allowed) => (decide(kind, allowed), allowed))
    },
    onPermission: (fn: () => void) => (changed = fn),
  }
  const web = createWeb({ capture: native as never, audio: fakeAudio().native as never })
  const answer = async (kind: Name, allowed: boolean) => {
    for (let i = 0; i < 50 && !waiting.has(kind); i++) await new Promise((resolve) => setTimeout(resolve, 1))
    const settle = waiting.get(kind)
    assert.ok(settle, `no prompt for ${kind}`)
    waiting.delete(kind)
    settle(allowed)
  }
  return { web, capture, asked, answer, decide }
}

const watch = (w: Web, name: Name) =>
  w.run<Promise<unknown>>(`navigator.permissions.query({ name: "${name}" }).then((s) => { globalThis.${name} = s; globalThis.${name}Changes = []; s.onchange = () => ${name}Changes.push(s.state) })`)

test('getUserMedia raises the prompt of a capability that was not asked for, and opens the device once it is allowed', async () => {
  const { web: w, capture, asked, answer } = asking({ camera: 'prompt', microphone: 'granted' })
  await watch(w, 'camera')
  assert.equal(w.run('camera.state'), 'prompt')
  const stream = gum(w, '{ video: true }')
  await answer('camera', true)
  assert.equal(await stream, 'ok')
  assert.deepEqual(asked, ['camera'])
  assert.deepEqual(capture.calls.map((c) => c[0]), ['devices', 'open'])
  assert.deepEqual(w.json('cameraChanges'), ['granted'])
  assert.equal(await gum(w, '{ video: true }'), 'ok')
  assert.deepEqual(asked, ['camera'], 'an allowed capability is not asked for again')
  w.close()
})

test('getUserMedia rejects NotAllowedError when the prompt is denied, opens nothing, and does not ask again', async () => {
  const { web: w, capture, asked, answer } = asking({ camera: 'prompt', microphone: 'prompt' })
  await watch(w, 'camera')
  const stream = gum(w, '{ video: true }')
  await answer('camera', false)
  assert.equal(await stream, 'NotAllowedError')
  assert.deepEqual(capture.named('open'), [])
  assert.equal(w.run('camera.state'), 'denied')
  assert.deepEqual(w.json('cameraChanges'), ['denied'])
  assert.equal(await gum(w, '{ video: true }'), 'NotAllowedError')
  assert.deepEqual(asked, ['camera'])
  w.close()
})

test('audio and video are asked for one after the other; a denial stops there', async () => {
  const both = asking({ camera: 'prompt', microphone: 'prompt' })
  const stream = gum(both.web, '{ audio: true, video: true }')
  await both.answer('microphone', true)
  await both.answer('camera', true)
  assert.equal(await stream, 'ok')
  assert.deepEqual(both.asked, ['microphone', 'camera'])
  assert.deepEqual(both.capture.named('open').map((c) => c[0]), ['audioinput', 'videoinput'])
  both.web.close()
  const first = asking({ camera: 'prompt', microphone: 'prompt' })
  const refused = gum(first.web, '{ audio: true, video: true }')
  await first.answer('microphone', false)
  assert.equal(await refused, 'NotAllowedError')
  assert.deepEqual(first.asked, ['microphone'])
  assert.deepEqual(first.capture.named('open'), [])
  assert.equal(await first.web.run<Promise<string>>('navigator.permissions.query({ name: "camera" }).then((s) => s.state)'), 'prompt')
  first.web.close()
})

test('constraints no device meets are refused before anybody is asked', async () => {
  const { web: w, asked } = asking({ camera: 'prompt', microphone: 'prompt' })
  assert.equal(await gum(w, '{ video: { width: { exact: 9999 } } }'), 'OverconstrainedError:width')
  assert.deepEqual(asked, [])
  w.close()
})

test('a permission status follows a decision made elsewhere', async () => {
  const { web: w, decide } = asking({ camera: 'prompt', microphone: 'prompt' })
  await watch(w, 'camera')
  await watch(w, 'microphone')
  decide('camera', true)
  assert.deepEqual(w.json('cameraChanges'), ['granted'])
  assert.deepEqual(w.json('microphoneChanges'), [])
  decide('camera', false)
  decide('microphone', false)
  assert.deepEqual(w.json('cameraChanges'), ['granted', 'denied'])
  assert.deepEqual(w.json('microphoneChanges'), ['denied'])
  w.close()
})

test('enumerateDevices: InputDeviceInfo with capabilities; labels hidden until permission is granted', async () => {
  const { web: w } = setup({ camera: 'prompt', microphone: 'granted' })
  const list = JSON.parse(await w.run<Promise<string>>('navigator.mediaDevices.enumerateDevices().then((l) => JSON.stringify(l.map((d) => [d.constructor.name, d.kind, d.label, d.deviceId, JSON.stringify(d.getCapabilities().width ?? null)])))'))
  assert.deepEqual(list, [
    ['InputDeviceInfo', 'audioinput', 'Mic', 'mic1', 'null'],
    ['InputDeviceInfo', 'videoinput', '', '', 'null'],
    ['InputDeviceInfo', 'videoinput', '', '', 'null'],
  ])
  assert.equal(await gum(w, '{ video: true }'), 'ok')
  const after = JSON.parse(await w.run<Promise<string>>('navigator.mediaDevices.enumerateDevices().then((l) => JSON.stringify(l.filter((d) => d.kind === "videoinput").map((d) => [d.label, JSON.stringify(d.getCapabilities().width), JSON.stringify(d)])))'))
  assert.deepEqual(after, [
    ['Front', '{"min":320,"max":1280}', '{"deviceId":"cam1","kind":"videoinput","label":"Front","groupId":"g1"}'],
    ['Back', '{"min":1920,"max":1920}', '{"deviceId":"cam2","kind":"videoinput","label":"Back","groupId":"g2"}'],
  ])
  assert.equal(w.json<Record<string, boolean>>('navigator.mediaDevices.getSupportedConstraints()')['facingMode'], true)
  w.close()
})

test('video.srcObject plays a camera stream: live, unseekable, following its tracks', async () => {
  const { web: w, audio } = setup()
  assert.equal(await gum(w, '{ audio: true, video: true }'), 'ok')
  w.run(`
    globalThis.v = document.createElement('video')
    document.body.append(v)
    globalThis.events = []
    for (const type of ['loadstart', 'loadedmetadata', 'loadeddata', 'play', 'playing', 'pause', 'ended', 'resize', 'error']) v.addEventListener(type, () => events.push(type))
    v.srcObject = stream
  `)
  await w.wait(10)
  const [[media, node, video, sound]] = audio.named('openStream') as [[number, number, number, number]]
  assert.equal(node, w.internals.idOf(w.run('v')))
  assert.deepEqual([video, sound], [2, 1])
  assert.deepEqual(w.json('[v.srcObject === stream, v.currentSrc, v.duration, v.videoWidth, v.videoHeight, v.readyState, v.seekable.length]'), [true, '', null, 640, 480, 4, 0])
  assert.equal(w.run('v.duration === Infinity'), true)
  assert.equal(await w.run<Promise<string>>('v.play().then(() => "ok", (e) => e.name)'), 'ok')
  w.run('v.currentTime = 5')
  assert.deepEqual(audio.named('media').filter((m) => m[1] === 2), [])
  w.run('stream.getVideoTracks()[0].enabled = false')
  assert.deepEqual(audio.named('streamEnabled').at(-1), [media, false])
  w.run('stream.getAudioTracks()[0].enabled = false')
  assert.deepEqual(audio.named('media').filter((m) => m[1] === 3).at(-1), [media, 3, 0])
  w.run('stream.getTracks().forEach((t) => t.stop())')
  await w.wait(10)
  assert.deepEqual(w.json('events'), ['loadstart', 'loadedmetadata', 'loadeddata', 'play', 'playing', 'pause', 'ended'])
  assert.equal(w.run('v.ended'), true)
  w.run('v.srcObject = null')
  assert.equal(w.run('v.srcObject'), null)
  assert.throws(() => w.run('v.srcObject = {}'), /MediaStream/)
  w.close()
})

test("createMediaStreamSource feeds the graph from the stream's first audio track", async () => {
  const { web: w, audio } = setup()
  assert.equal(await gum(w, '{ audio: true }'), 'ok')
  w.run('globalThis.ctx = new AudioContext(); globalThis.src = ctx.createMediaStreamSource(stream); src.connect(ctx.destination)')
  const created = audio.named('createNode').at(-1) as number[]
  assert.equal(created[2], 7)
  assert.deepEqual(audio.named('streamNode'), [[created[1], 1]])
  assert.deepEqual(w.json('[src.mediaStream === stream, src.numberOfInputs, src.numberOfOutputs, src instanceof MediaStreamAudioSourceNode]'), [true, 0, 1, true])
  w.run('stream.getAudioTracks()[0].enabled = false')
  assert.deepEqual(audio.named('streamNode').at(-1), [created[1], 0])
  assert.equal(w.run('(() => { try { ctx.createMediaStreamSource(new MediaStream()) } catch (e) { return e.name } })()'), 'InvalidStateError')
  w.close()
})

test('MediaRecorder records a camera track from the frames the capture native hands out', async () => {
  const capture = fakeCapture()
  let seq = 0
  ;(capture.native as Record<string, unknown>).frame = (_source: number, seen: number) => {
    if (seq > 5) return null
    seq++
    return seq > seen ? { seq, width: 4, height: 2, data: new Uint8Array(32).fill(seq * 10) } : null
  }
  const audio = fakeAudio()
  const encoded: string[] = []
  const open = new Map<number, (e: Record<string, unknown>) => void>()
  const codecs = {
    supported: (config: Record<string, unknown>) => String(config.codec).startsWith('avc1') || config.codec === 'mp4a.40.2',
    open(_config: Record<string, unknown>, emit: (e: Record<string, unknown>) => void) {
      open.set(open.size + 1, emit)
      return open.size
    },
    encodeVideo(id: number, rgba: Uint8Array, width: number, height: number, timestamp: number) {
      encoded.push(`${width}x${height} ${rgba[0]}`)
      const first = encoded.length === 1
      setTimeout(() => {
        open.get(id)!({ type: 'taken' })
        open.get(id)!({ type: 'chunk', timestamp, duration: null, key: first, data: new Uint8Array([1, 2, 3]), codedWidth: first ? width : null, codedHeight: first ? height : null,
          ...(first && { description: new Uint8Array([1, 0x42, 0xe0, 0x0a, 0xff, 0xe0, 0]) }) })
      }, 1)
      return true
    },
    flush(id: number, flush: number) {
      setTimeout(() => open.get(id)!({ type: 'flushed', id: flush }), 5)
      return true
    },
    close() {},
    decode: () => false,
    encodeAudio: () => false,
  }
  const w = createWeb({ capture: capture.native as never, audio: audio.native as never, codecs: codecs as never })
  assert.equal(await gum(w, '{ video: true }'), 'ok')
  w.run(`
    globalThis.log = []
    globalThis.recorder = new MediaRecorder(stream)
    recorder.ondataavailable = (e) => log.push(['data', e.data.size, e.data.type])
    recorder.onstop = () => log.push(['stop'])
    recorder.start()
  `)
  await w.wait(150)
  w.run('recorder.stop()')
  await w.wait(50)
  assert.ok(encoded.length >= 3, `camera frames reached the encoder: ${encoded.join(', ')}`)
  assert.ok(encoded.every((e) => e.startsWith('4x2 ')), encoded.join(', '))
  assert.equal(new Set(encoded).size, encoded.length, 'each camera frame once')
  const log = w.json<unknown[][]>('log')
  assert.equal(log.at(-1)?.[0], 'stop')
  const data = log.find((l) => l[0] === 'data')!
  assert.ok((data[1] as number) > 0 && data[2] === 'video/mp4;codecs=avc1', JSON.stringify(log))
  w.close()
})

test('MediaRecorder records WebM like Chrome where the system encodes VP8, and says so in its type', async () => {
  const capture = fakeCapture()
  let seq = 0
  ;(capture.native as Record<string, unknown>).frame = (_source: number, seen: number) => {
    if (seq > 8) return null
    seq++
    return seq > seen ? { seq, width: 4, height: 2, data: new Uint8Array(32).fill(seq * 10) } : null
  }
  const audio = fakeAudio()
  const encoded: string[] = []
  const open = new Map<number, (e: Record<string, unknown>) => void>()
  const codecs = {
    supported: (config: Record<string, unknown>) => ['vp8', 'opus', 'mp4a.40.2'].includes(String(config.codec)) || String(config.codec).startsWith('avc1'),
    open(_config: Record<string, unknown>, emit: (e: Record<string, unknown>) => void) {
      open.set(open.size + 1, emit)
      return open.size
    },
    encodeVideo(id: number, rgba: Uint8Array, width: number, height: number, timestamp: number) {
      encoded.push(`${width}x${height} ${rgba[0]}`)
      const first = encoded.length === 1 || encoded.length === 5
      setTimeout(() => {
        open.get(id)!({ type: 'taken' })
        open.get(id)!({ type: 'chunk', timestamp, duration: null, key: first, data: new Uint8Array([1, 2, 3]), codedWidth: first ? width : null, codedHeight: first ? height : null,
        })
      }, 1)
      return true
    },
    flush(id: number, flush: number) {
      setTimeout(() => open.get(id)!({ type: 'flushed', id: flush }), 5)
      return true
    },
    close() {},
    decode: () => false,
    encodeAudio: () => false,
  }
  const w = createWeb({ capture: capture.native as never, audio: audio.native as never, codecs: codecs as never })
  assert.equal(await gum(w, '{ video: true }'), 'ok')
  w.run(`
    globalThis.log = []
    globalThis.recorder = new MediaRecorder(stream)
    recorder.ondataavailable = async (e) => log.push(['data', e.data.size, e.data.type, Array.from(new Uint8Array(await e.data.arrayBuffer()).subarray(0, 4))])
    globalThis.types = ['video/webm', 'video/webm;codecs=vp8', 'video/webm;codecs=vp9', 'video/webm;codecs=h264', 'audio/webm;codecs=opus', 'video/mp4;codecs=vp8', 'audio/webm;codecs=mp4a.40.2'].map((t) => MediaRecorder.isTypeSupported(t))
    recorder.onstop = () => log.push(['stop'])
    recorder.start(60)
  `)
  await w.wait(400)
  w.run('recorder.stop()')
  await w.wait(50)
  assert.ok(encoded.length >= 3, `camera frames reached the encoder: ${encoded.join(', ')}`)
  assert.ok(encoded.every((e) => e.startsWith('4x2 ')), encoded.join(', '))
  assert.equal(new Set(encoded).size, encoded.length, 'each camera frame once')
  const log = w.json<unknown[][]>('log')
  assert.ok(log.some((l) => l[0] === 'stop'), JSON.stringify(log))
  const data = log.filter((l) => l[0] === 'data' && (l[1] as number) > 0)
  assert.ok(data.length >= 2 && data.every((d) => d[2] === 'video/webm;codecs=vp8'), JSON.stringify(log))
  assert.deepEqual(data[0]![3], [0x1a, 0x45, 0xdf, 0xa3], 'the first slice opens the EBML document')
  assert.ok(data.slice(1).every((d) => String(d[3]) === String([0x1f, 0x43, 0xb6, 0x75])), `later slices go on with clusters: ${JSON.stringify(data)}`)
  assert.deepEqual(w.json('types'), [true, true, false, false, true, false, false], 'VP9 needs a VP9 encoder; no H.264 or AAC in WebM, no VP8 in MP4')
  w.close()
})

const RECORDER_TYPES = [
  'video/webm', 'video/webm;codecs=vp8', 'video/webm;codecs=vp9', 'video/webm;codecs=vp8,opus', 'video/webm;codecs=h264', 'video/x-matroska;codecs=avc1',
  'audio/webm', 'audio/webm;codecs=opus', 'audio/webm;codecs=mp4a.40.2', 'video/mp4', 'video/mp4;codecs=avc1,mp4a.40.2', 'video/mp4;codecs=vp9', 'audio/mp4', '',
] as const

async function recorderAnswers(encodes: string[], plays: string[]): Promise<{ types: Record<string, boolean>; video: string; audio: string }> {
  const capture = fakeCapture()
  ;(capture.native as Record<string, unknown>).frame = () => null
  const codecs = {
    supported: (config: Record<string, unknown>) => encodes.some((c) => String(config.codec).startsWith(c)),
    open: () => 1,
    encodeVideo: () => true,
    encodeAudio: () => true,
    flush: () => true,
    close() {},
    decode: () => false,
  }
  const audioNative = new Proxy(fakeAudio().native as Record<string, unknown>, { get: (target, name: string) => (name === 'videoTypes' ? plays : target[name]) })
  const w = createWeb({ capture: capture.native as never, audio: audioNative as never, codecs: codecs as never })
  const types = w.json<boolean[]>(`${JSON.stringify(RECORDER_TYPES)}.map((t) => MediaRecorder.isTypeSupported(t))`)
  const started = async (constraints: string) => {
    assert.equal(await gum(w, constraints), 'ok')
    w.run('globalThis.recorder = new MediaRecorder(stream); globalThis.started = null; recorder.onstart = () => (started = recorder.mimeType); try { recorder.start() } catch (e) { started = e.name }')
    await w.wait(20)
    const type = w.json<string>('started')
    w.run('recorder.state !== "inactive" && recorder.stop(); stream.getTracks().forEach((t) => t.stop())')
    return type
  }
  const video = await started('{ video: true }')
  const audio = await started('{ audio: true }')
  w.close()
  return { types: Object.fromEntries(RECORDER_TYPES.map((t, i) => [t, types[i]!])), video, audio }
}

const MAC_PLAYS = ['video/mp4', 'video/quicktime', 'video/x-m4v', 'audio/mp4', 'audio/x-m4a']
const LINUX_PLAYS = [...MAC_PLAYS, 'video/webm', 'audio/webm', 'video/ogg', 'video/x-matroska']

test('MediaRecorder answers isTypeSupported from what the system encodes; by default WebM first, as Chrome, where the runtime also plays it', async () => {
  const mac = await recorderAnswers(['avc1', 'mp4a.40.2', 'opus'], MAC_PLAYS)
  assert.deepEqual(mac.types, {
    'video/webm': false, 'video/webm;codecs=vp8': false, 'video/webm;codecs=vp9': false, 'video/webm;codecs=vp8,opus': false, 'video/webm;codecs=h264': false, 'video/x-matroska;codecs=avc1': false,
    'audio/webm': true, 'audio/webm;codecs=opus': true, 'audio/webm;codecs=mp4a.40.2': false, 'video/mp4': true, 'video/mp4;codecs=avc1,mp4a.40.2': true, 'video/mp4;codecs=vp9': false, 'audio/mp4': true, '': true,
  }, 'VideoToolbox has no VP8/VP9 encoder: no video WebM; Opus from AudioToolbox fills audio WebM')
  assert.deepEqual([mac.video, mac.audio], ['video/mp4;codecs=avc1', 'audio/mp4;codecs=mp4a.40.2'], 'macOS cannot play WebM back, so a recording made without a type stays MP4')
  const opusOnly = await recorderAnswers(['avc1', 'opus'], MAC_PLAYS)
  assert.equal(opusOnly.audio, 'audio/webm;codecs=opus', 'what the system can encode comes before what it can play')
  const linux = await recorderAnswers(['vp8', 'vp09', 'opus'], LINUX_PLAYS)
  assert.deepEqual(linux.types, {
    'video/webm': true, 'video/webm;codecs=vp8': true, 'video/webm;codecs=vp9': true, 'video/webm;codecs=vp8,opus': true, 'video/webm;codecs=h264': false, 'video/x-matroska;codecs=avc1': false,
    'audio/webm': true, 'audio/webm;codecs=opus': true, 'audio/webm;codecs=mp4a.40.2': false, 'video/mp4': false, 'video/mp4;codecs=avc1,mp4a.40.2': false, 'video/mp4;codecs=vp9': false, 'audio/mp4': false, '': true,
  }, 'GStreamer without x264 or an AAC encoder: WebM only')
  assert.deepEqual([linux.video, linux.audio], ['video/webm;codecs=vp8', 'audio/webm;codecs=opus'])
  const allLinux = await recorderAnswers(['avc1', 'mp4a.40.2', 'vp8', 'vp09', 'opus'], LINUX_PLAYS)
  assert.deepEqual([allLinux.video, allLinux.audio], ['video/webm;codecs=vp8', 'audio/mp4;codecs=mp4a.40.2'], 'with every plugin Linux video defaults to WebM, as Chrome; audio to what <audio> plays back')
  const vp8Only = await recorderAnswers(['vp8', 'opus'], LINUX_PLAYS)
  assert.deepEqual([vp8Only.types['video/webm;codecs=vp9'], vp8Only.types['video/webm']], [false, true])
})

test('MediaRecorder still stops after its audio encoder fails, with the tap holding samples', async () => {
  const capture = fakeCapture()
  const audio = fakeAudio()
  const taps: string[] = []
  const native = new Proxy(audio.native as Record<string, unknown>, {
    get: (target, name: string) => {
      if (name === 'tapOpen') return () => (taps.push('open'), 5)
      if (name === 'tapRead') return () => (taps.push('read'), new Float32Array(2 * 960).fill(0.25))
      if (name === 'tapClose') return () => taps.push('close')
      return target[name]
    },
  })
  const open = new Map<number, (e: Record<string, unknown>) => void>()
  const codecs = {
    supported: (config: Record<string, unknown>) => config.codec === 'opus',
    open(_config: Record<string, unknown>, emit: (e: Record<string, unknown>) => void) {
      open.set(open.size + 1, emit)
      return open.size
    },
    encodeAudio(id: number) {
      setTimeout(() => open.get(id)?.({ type: 'error', message: 'the GStreamer element capsfilter is missing' }), 1)
      return true
    },
    encodeVideo: () => false,
    flush: () => true,
    close() {},
    decode: () => false,
  }
  const w = createWeb({ capture: capture.native as never, audio: native as never, codecs: codecs as never })
  assert.equal(await gum(w, '{ audio: true }'), 'ok')
  w.run(`
    globalThis.log = []
    globalThis.recorder = new MediaRecorder(stream)
    recorder.onerror = (e) => log.push(['error', e.error.name, e.error.message])
    recorder.ondataavailable = (e) => log.push(['data', e.data.type])
    recorder.onstop = () => log.push(['stop', recorder.state])
    recorder.start()
  `)
  await w.wait(200)
  assert.deepEqual(w.json('log'), [
    ['error', 'EncodingError', 'the GStreamer element capsfilter is missing'],
    ['data', 'audio/webm;codecs=opus'],
    ['stop', 'inactive'],
  ])
  assert.ok(taps.includes('read') && taps.at(-1) === 'close', taps.join(' '))
  w.close()
})

test('a canvas stream plays in a <video>: its frames go to a native source while it plays', async () => {
  const { web: w, audio } = setup()
  w.run(`
    globalThis.canvas = document.createElement('canvas'); canvas.width = 4; canvas.height = 2
    canvas.getContext('2d').fillRect(0, 0, 4, 2)
    globalThis.video = document.createElement('video')
    document.body.append(canvas, video)
    video.srcObject = canvas.captureStream()
  `)
  await w.wait(30)
  assert.equal(audio.named('openStream')[0]?.[2], 77, 'the video element opens the canvas source')
  const pushed = audio.named('pushFrame')
  assert.ok(pushed.length >= 1, 'the current picture is pushed at once')
  assert.deepEqual([pushed[0]![0], pushed[0]![2], pushed[0]![3]], [77, 4, 2])
  w.run('setTimeout(() => canvas.getContext("2d").fillRect(0, 0, 1, 1))')
  await w.wait(30)
  assert.ok(audio.named('pushFrame').length > pushed.length, 'a new drawing is pushed')
  w.run('video.srcObject = null')
  await w.wait(10)
  const after = audio.named('pushFrame').length
  w.run('setTimeout(() => canvas.getContext("2d").fillRect(1, 1, 1, 1))')
  await w.wait(30)
  assert.equal(audio.named('pushFrame').length, after, 'nothing is pushed once nobody plays it')
  w.close()
})
