import assert from 'node:assert/strict'
import { test } from 'node:test'
import { createWeb, type Web } from './harness.ts'
import { NETWORK_MODEL } from './mock/network.ts'

interface Call {
  name: string
  args: unknown[]
}

function fakeAudio() {
  const calls: Call[] = []
  let callback: ((kind: number, id: number) => void) | null = null
  const record = (name: string) => (...args: unknown[]) => {
    calls.push({ name, args })
  }
  const media = new Map<number, number>()
  const presents: number[] = []
  const native = {
    sampleRate: 48000,
    onEvent(fn: (kind: number, id: number) => void) {
      callback = fn
    },
    createContext: record('createContext'),
    createOfflineContext: record('createOfflineContext'),
    startRendering(ctx: number, buffer: number) {
      calls.push({ name: 'startRendering', args: [ctx, buffer] })
      const starts = calls.filter((c) => c.name === 'start').map((c) => c.args[0] as number)
      const shape = calls.find((c) => c.name === 'createOfflineContext' && c.args[0] === ctx)!.args
      return Promise.resolve({ length: shape[3], sampleRate: shape[4], numberOfChannels: shape[2], ended: starts })
    },
    setRunning: record('setRunning'),
    setFilterType: record('setFilterType'),
    setDelayMax: (...a: unknown[]) => (record('setDelayMax')(...a), (a[1] as number) < 170),
    setCurve(node: number, curve: Float32Array | null) {
      calls.push({ name: 'setCurve', args: [node, curve && Array.from(curve)] })
    },
    setOversample: record('setOversample'),
    setImpulse: (...a: unknown[]) => (record('setImpulse')(...a), true),
    reduction: () => -7.5,
    biquadResponse: (_type: number, _f: number, _d: number, _q: number, _g: number, _rate: number, frequencies: Float32Array) => new Float32Array(frequencies.length * 2).fill(0.5),
    analyse: (_node: number, what: number, fftSize: number) => (what === 1 || what === 3 ? new Uint8Array(what === 1 ? fftSize : fftSize / 2).fill(7) : new Float32Array(what === 0 ? fftSize : fftSize / 2).fill(-3)),
    closeContext: record('closeContext'),
    time: () => 1.5,
    createNode: record('createNode'),
    connect: record('connect'),
    disconnect: record('disconnect'),
    automate: record('automate'),
    automateCurve: record('automateCurve'),
    paramValue: () => 0.25,
    setWave: (...a: unknown[]) => (record('setWave')(...a), true),
    createPeriodicWave(wave: number, real: Float32Array, imag: Float32Array, normalize: boolean, rate: number) {
      calls.push({ name: 'createPeriodicWave', args: [wave, Array.from(real), Array.from(imag), normalize, rate] })
      return true
    },
    setPeriodicWave: record('setPeriodicWave'),
    releasePeriodicWave: record('releasePeriodicWave'),
    setLoop: record('setLoop'),
    setPanner: record('setPanner'),
    setBuffer: record('setBuffer'),
    start: record('start'),
    stop: record('stop'),
    release: record('release'),
    decode(buffer: number, data: ArrayBuffer, rate: number) {
      const bytes = new Uint8Array(data)
      calls.push({ name: 'decode', args: [buffer, bytes.length, rate] })
      if (bytes[0] !== 0x52) return Promise.reject(new Error('unsupported audio'))
      return Promise.resolve({ length: 4800, sampleRate: 48000, numberOfChannels: 2 })
    },
    createBuffer(buffer: number, sampleRate: number, channels: Float32Array[]) {
      calls.push({ name: 'createBuffer', args: [buffer, sampleRate, channels.length, channels[0]?.[0]] })
    },
    channelData: () => [new Float32Array(4800).fill(0.5), new Float32Array(4800)],
    releaseBuffer: record('releaseBuffer'),
    openMedia(id: number, node: number, body: Uint8Array | number | string) {
      if (typeof body === 'string') {
        if (body.endsWith('/abroad.mp3')) return Promise.reject(new TypeError('Failed to fetch'))
        if (body.endsWith('/broken.mp3')) return Promise.reject(new Error('the media is not audio'))
        if (!body.endsWith('/packaged.mp3')) return null
        calls.push({ name: 'openMedia', args: [id, body, node] })
        media.set(id, 0)
        return Promise.resolve({ duration: 4600, sampleRate: 44100, numberOfChannels: 2 })
      }
      calls.push({ name: 'openMedia', args: [id, typeof body === 'number' ? 'held' : body.length, node] })
      if (typeof body !== 'number' && body[0] !== 0x52) return Promise.reject(new Error('unsupported audio'))
      media.set(id, 0)
      return Promise.resolve({ duration: 2, sampleRate: 44100, numberOfChannels: 2 })
    },
    media(id: number, op: number, value: number) {
      calls.push({ name: 'media', args: [id, op, value] })
      if (op === 2) media.set(id, value)
    },
    mediaTime: (id: number) => media.get(id) ?? 0,
    closeMedia: record('closeMedia'),
    videoTypes: ['video/mp4'],
    openVideo(id: number, node: number, body: Uint8Array | number | string, opaque?: boolean) {
      if (typeof body === 'string') return null
      calls.push({ name: 'openVideo', args: [id, node, typeof body === 'number' ? 'held' : body.length, opaque] })
      if (typeof body !== 'number' && body[0] !== 0x52) return Promise.reject(new Error('unsupported video'))
      media.set(id, 0)
      return Promise.resolve({ duration: 3, width: 64, height: 48, audio: 1 })
    },
    present(id: number) {
      calls.push({ name: 'present', args: [id] })
      return presents.shift() ?? 0
    },
    videoSize: () => [96, 72],
    clearVideo: record('clearVideo'),
  }
  return {
    native,
    calls,
    presents,
    named: (name: string) => calls.filter((c) => c.name === name).map((c) => c.args),
    emit: (kind: number, id: number) => callback?.(kind, id),
  }
}

function web(): { web: Web; audio: ReturnType<typeof fakeAudio> } {
  const audio = fakeAudio()
  return { web: createWeb({ audio: audio.native as never }), audio }
}

const WAV = 'data:audio/wav;base64,' + Buffer.from('RIFF....WAVEfmt ').toString('base64')

test('a new AudioContext starts suspended, then runs with statechange unless suspended first', { timeout: 2000 }, async (t) => {
  const { web: w, audio } = web()
  t.after(() => w.close())
  await w.run(`
    globalThis.log = []
    globalThis.a = new AudioContext()
    globalThis.b = new AudioContext()
    const ready = new Promise(resolve => {
      a.onstatechange = () => {
        log.push('a ' + a.state)
        resolve()
      }
    })
    b.onstatechange = () => log.push('b ' + b.state)
    log.push('a ' + a.state + ' ' + a.currentTime, 'b ' + b.state)
    b.suspend()
    ready
  `)
  assert.deepEqual(w.json('log'), ['a suspended 0', 'b suspended', 'a running'])
  assert.deepEqual(w.json('[a.state, a.currentTime, b.state]'), ['running', 1.5, 'suspended'])
  assert.deepEqual(audio.named('setRunning').map((c) => c[1]), [false])
})

test('a beep: the graph, its automation, start and stop go to the audio thread', async () => {
  const { web: w, audio } = web()
  w.run('globalThis.ctx = new AudioContext()')
  await w.wait(5)
  w.run(`
    const osc = ctx.createOscillator()
    const gain = ctx.createGain()
    osc.type = 'square'
    osc.frequency.value = 880
    gain.gain.setValueAtTime(0, ctx.currentTime)
    gain.gain.linearRampToValueAtTime(1, ctx.currentTime + 0.01)
    gain.gain.exponentialRampToValueAtTime(0.001, ctx.currentTime + 0.2)
    osc.connect(gain).connect(ctx.destination)
    osc.start()
    osc.stop(ctx.currentTime + 0.25)
    globalThis.result = { state: ctx.state, rate: ctx.sampleRate, time: ctx.currentTime, value: gain.gain.value }
  `)
  const [[ctx, dest]] = audio.named('createContext') as [[number, number]]
  const nodes = audio.named('createNode') as [number, number, number][]
  assert.deepEqual(nodes.map((n) => [n[0], n[2]]), [[ctx, 2], [ctx, 1]])
  const [osc, gain] = nodes.map((n) => n[1])
  assert.deepEqual(audio.named('setWave'), [[osc, 0, 48000], [osc, 1, 48000]], 'a sine until the type is set')
  assert.deepEqual(audio.named('automate'), [
    [osc, 0, 0, 880, 0, 0],
    [gain, 0, 1, 0, 1.5, 0],
    [gain, 0, 2, 1, 1.5 + 0.01, 0],
    [gain, 0, 3, 0.001, 1.5 + 0.2, 0],
  ])
  assert.deepEqual(audio.named('connect'), [[osc, gain, -1], [gain, dest, -1]])
  assert.deepEqual(audio.named('start'), [[osc, 0, 0, -1]])
  assert.deepEqual(audio.named('stop'), [[osc, 1.5 + 0.25]])
  assert.deepEqual(w.json('result'), { state: 'running', rate: 48000, time: 1.5, value: 0.25 })
  w.close()
})

test('ended comes back as the node\'s event, also for a node the page kept no reference to', async () => {
  const { web: w, audio } = web()
  w.run(`
    globalThis.ended = 0
    const ctx = new AudioContext()
    ;(() => {
      const osc = ctx.createOscillator()
      osc.connect(ctx.destination)
      osc.onended = () => { globalThis.ended++ }
      osc.start(0)
      osc.stop(0.1)
    })()
  `)
  const [[, osc]] = audio.named('createNode') as [[number, number]]
  audio.emit(0, osc)
  assert.equal(w.run('globalThis.ended'), 1)
  audio.emit(0, osc)
  assert.equal(w.run('globalThis.ended'), 1)
  w.close()
})

test('errors pages rely on', () => {
  const { web: w } = web()
  const errors = w.json<string[]>(`(() => {
    const ctx = new AudioContext()
    const out = []
    const osc = ctx.createOscillator()
    try { osc.stop() } catch (e) { out.push(e.name) }
    osc.start()
    try { osc.start() } catch (e) { out.push(e.name) }
    try { ctx.createGain().gain.exponentialRampToValueAtTime(0, 1) } catch (e) { out.push(e.name) }
    try { ctx.createGain().gain.setValueAtTime(1, -1) } catch (e) { out.push(e.name) }
    try { osc.type = 'custom' } catch (e) { out.push(e.name) }
    try { new AudioContext().createGain().connect(ctx.destination) } catch (e) { out.push(e.name) }
    try { new AudioBuffer({ length: 0, sampleRate: 48000 }) } catch (e) { out.push(e.name) }
    try { new BaseAudioContext() } catch (e) { out.push(e.name) }
    return out
  })()`)
  assert.deepEqual(errors, ['InvalidStateError', 'InvalidStateError', 'RangeError', 'RangeError', 'InvalidStateError', 'InvalidAccessError', 'NotSupportedError', 'TypeError'])
  w.close()
})

test('suspend freezes currentTime, resume and close change state with statechange', async () => {
  const { web: w, audio } = web()
  w.run(`
    globalThis.states = []
    globalThis.ctx = new AudioContext()
    globalThis.change = () => new Promise((done) => ctx.addEventListener('statechange', () => done(ctx.state), { once: true }))
  `)
  await w.run<Promise<string>>(`ctx.state === 'running' ? 'running' : change()`)
  w.run(`
    ctx.onstatechange = () => states.push(ctx.state)
    globalThis.suspended = change()
    ctx.suspend()
  `)
  assert.equal(w.run('ctx.state'), 'suspended')
  assert.equal(w.run('ctx.currentTime'), 1.5)
  assert.equal(await w.run<Promise<string>>('suspended'), 'suspended')
  assert.equal(await w.run<Promise<string>>('Promise.all([change(), ctx.resume()]).then(([state]) => state)'), 'running')
  assert.equal(await w.run<Promise<string>>('Promise.all([change(), ctx.close()]).then(([state]) => state)'), 'closed')
  assert.deepEqual(w.json('states'), ['suspended', 'running', 'closed'])
  assert.deepEqual(audio.named('setRunning').map((a) => a[1]), [false, true])
  assert.equal(audio.named('closeContext').length, 1)
  assert.equal(await w.run<Promise<string>>('ctx.resume().catch((e) => e.name)'), 'InvalidStateError')
  w.close()
})

test('decodeAudioData and buffer sources: decoded natively, the page\'s own samples uploaded at start', async () => {
  const { web: w, audio } = web()
  const result = await w.run<Promise<unknown>>(`(async () => {
    const ctx = new AudioContext()
    const bytes = new Uint8Array([0x52, 0x49, 0x46, 0x46, 1, 2, 3]).buffer
    const decoded = await ctx.decodeAudioData(bytes)
    const src = ctx.createBufferSource()
    src.buffer = decoded
    src.loop = true
    src.playbackRate.value = 2
    src.connect(ctx.destination)
    src.start(0, 0.5)
    const made = ctx.createBuffer(1, 100, 22050)
    made.getChannelData(0)[0] = 0.75
    const src2 = new AudioBufferSourceNode(ctx, { buffer: made })
    src2.start()
    let failed = ''
    await ctx.decodeAudioData(new Uint8Array([1, 2]).buffer).catch((e) => { failed = e.name })
    return { length: decoded.length, rate: decoded.sampleRate, channels: decoded.numberOfChannels, duration: decoded.duration, first: decoded.getChannelData(0)[0], failed }
  })()`)
  assert.deepEqual(JSON.parse(JSON.stringify(result)), { length: 4800, rate: 48000, channels: 2, duration: 0.1, first: 0.5, failed: 'EncodingError' })
  const decodes = audio.named('decode') as [number, number][]
  const sets = audio.named('setBuffer') as [number, number][]
  assert.equal(sets[0]![1], decodes[0]![0])
  const uploads = audio.named('createBuffer')
  assert.deepEqual(uploads.map((u) => u.slice(1)), [[22050, 1, 0.75]])
  assert.equal(sets[1]![1], uploads[0]![0])
  assert.deepEqual((audio.named('setLoop') as unknown[][])[0]!.slice(1), [true, 0, 0])
  const starts = audio.named('start') as number[][]
  assert.deepEqual(starts[0]!.slice(1), [0, 0.5, -1])
  w.close()
})

test('PeriodicWave: its coefficients as the spec fills them in, and an oscillator that plays it', () => {
  const { web: w, audio } = web()
  const result = w.json<Record<string, unknown>>(`(() => {
    const ctx = new AudioContext()
    const errors = []
    const tryIt = (f) => { try { f(); errors.push('none') } catch (e) { errors.push(e.name) } }
    const plain = new PeriodicWave(ctx)
    const custom = ctx.createPeriodicWave([5, 0.5, 0.25], [9, 1, 0], { disableNormalization: true })
    new PeriodicWave(ctx, { imag: [0, 0, 1] })
    tryIt(() => ctx.createPeriodicWave([0, 1], [0, 1, 2]))
    tryIt(() => new PeriodicWave(ctx, { real: [1] }))
    tryIt(() => new OscillatorNode(ctx, { type: 'custom' }))
    tryIt(() => new OscillatorNode(ctx, { type: 'bogus' }))
    tryIt(() => ctx.createPeriodicWave([0, Infinity], [0, 1]))
    tryIt(() => ctx.createDelay(NaN))
    const osc = new OscillatorNode(ctx, { periodicWave: custom })
    const type = osc.type
    tryIt(() => { osc.type = 'custom' })
    osc.type = 'triangle'
    return { type, after: osc.type, errors, same: plain === custom }
  })()`)
  assert.deepEqual(result, { type: 'custom', after: 'triangle', errors: ['IndexSizeError', 'IndexSizeError', 'InvalidStateError', 'TypeError', 'TypeError', 'TypeError', 'InvalidStateError'], same: false })
  const waves = audio.named('createPeriodicWave')
  assert.deepEqual(waves.map((c) => c.slice(1)), [
    [[0, 0], [0, 1], true, 48000],
    [[0, 0.5, 0.25], [0, 1, 0], false, 48000],
    [[0, 0, 0], [0, 0, 1], true, 48000],
  ])
  const osc = (audio.named('createNode') as number[][]).at(-1)![1]
  assert.deepEqual(audio.named('setPeriodicWave'), [[osc, waves[1]![0]]])
  assert.deepEqual(audio.named('setWave').filter((c) => c[0] === osc), [[osc, 3, 48000]])
  w.close()
})

test('the effect nodes: their kinds, settings and checks reach the audio thread', () => {
  const { web: w, audio } = web()
  const result = w.json<Record<string, unknown>>(`(() => {
    const ctx = new AudioContext()
    const errors = []
    const tryIt = (f) => { try { f(); errors.push('none') } catch (e) { errors.push(e.name) } }
    const f = ctx.createBiquadFilter()
    f.type = 'highpass'
    f.type = 'bogus'
    const mag = new Float32Array(3), phase = new Float32Array(3)
    f.getFrequencyResponse(new Float32Array([100, 1000, 10000]), mag, phase)
    tryIt(() => f.getFrequencyResponse(new Float32Array(3), new Float32Array(2), new Float32Array(3)))
    const d = ctx.createDelay(1.2)
    tryIt(() => ctx.createDelay(0))
    tryIt(() => ctx.createDelay(200))
    tryIt(() => ctx.createDelay(175))
    const ws = ctx.createWaveShaper()
    const curve = new Float32Array([-1, 0, 1])
    ws.curve = curve
    curve[0] = 5
    tryIt(() => { ws.curve = new Float32Array(1) })
    ws.oversample = '2x'
    ws.oversample = '8x'
    const c = ctx.createDynamicsCompressor()
    const conv = ctx.createConvolver()
    tryIt(() => { conv.buffer = new AudioBuffer({ length: 10, sampleRate: 44100 }) })
    tryIt(() => { conv.buffer = new AudioBuffer({ length: 10, sampleRate: 48000, numberOfChannels: 4 }) })
    conv.buffer = new AudioBuffer({ length: 10, sampleRate: 48000, numberOfChannels: 2 })
    const a = ctx.createAnalyser()
    tryIt(() => { a.fftSize = 1000 })
    tryIt(() => { a.minDecibels = -20 })
    tryIt(() => { a.smoothingTimeConstant = 2 })
    a.fftSize = 64
    const bytes = new Uint8Array(100), floats = new Float32Array(10)
    a.getByteTimeDomainData(bytes)
    a.getFloatFrequencyData(floats)
    return {
      type: f.type, mag: Array.from(mag), errors, delayMax: d.delayTime.maxValue, curve: Array.from(ws.curve), oversample: ws.oversample,
      reduction: c.reduction, threshold: c.threshold.value, bins: a.frequencyBinCount, bytes: [bytes[0], bytes[63], bytes[64]], floats: floats[9],
      convolverChannels: conv.buffer.numberOfChannels, nyquist: f.frequency.maxValue,
    }
  })()`)
  assert.deepEqual(result, {
    type: 'highpass', mag: [0.5, 0.5, 0.5], errors: ['InvalidAccessError', 'NotSupportedError', 'NotSupportedError', 'RangeError', 'InvalidStateError', 'NotSupportedError', 'NotSupportedError', 'IndexSizeError', 'IndexSizeError', 'IndexSizeError'],
    delayMax: Math.fround(1.2), curve: [-1, 0, 1], oversample: '2x', reduction: -7.5, threshold: -24, bins: 32, bytes: [7, 7, 0], floats: -3, convolverChannels: 2, nyquist: 24000,
  })
  const created = audio.named('createNode') as number[][]
  assert.deepEqual(created.map((n) => n[2]), [10, 11, 11, 12, 13, 14, 15])
  assert.deepEqual(audio.named('release').map((c) => c[0]), [created[2]![1]], 'the delay that did not fit is let go at once')
  assert.deepEqual(audio.named('setFilterType').map((c) => c[1]), [1])
  assert.deepEqual(audio.named('setDelayMax').map((c) => c.slice(1)), [[1.2, 48000], [175, 48000]])
  assert.deepEqual(audio.named('setCurve').map((c) => c[1]), [[-1, 0, 1]])
  assert.deepEqual(audio.named('setOversample').map((c) => c[1]), [2])
  assert.deepEqual(audio.named('setImpulse').map((c) => c[2]), [true])
  w.close()
})

test('a PannerNode and the context\'s AudioListener: params, attributes and their checks reach the audio thread', () => {
  const { web: w, audio } = web()
  w.run(`
    const ctx = new AudioContext()
    const p = ctx.createPanner()
    const errors = []
    const tryIt = (f) => { try { f(); errors.push('none') } catch (e) { errors.push(e.name) } }
    p.panningModel = 'HRTF'
    p.panningModel = 'bogus'
    p.distanceModel = 'linear'
    p.refDistance = 3
    p.rolloffFactor = 0.6
    p.maxDistance = 400
    p.coneOuterGain = 0.25
    tryIt(() => { p.refDistance = -1 })
    tryIt(() => { p.maxDistance = 0 })
    tryIt(() => { p.rolloffFactor = -0.1 })
    tryIt(() => { p.coneOuterGain = 2 })
    tryIt(() => { p.refDistance = NaN })
    tryIt(() => { p.channelCount = 3 })
    tryIt(() => { p.channelCountMode = 'max' })
    tryIt(() => { p.channelCount = 1 })
    tryIt(() => new PannerNode(ctx, { panningModel: 'stereo' }))
    p.positionX.linearRampToValueAtTime(5, 2)
    p.setPosition(1, 2, 3)
    p.orientationY.setValueCurveAtTime([0, 1], 0, 10)
    tryIt(() => p.setOrientation(0, 0, 1))
    const l = ctx.listener
    l.setOrientation(1, 0, 0, 0, 1, 0)
    l.positionX.value = 7
    const src = ctx.createBufferSource()
    src.connect(p).connect(ctx.destination)
    src.connect(l.positionY)
    const q = new PannerNode(ctx, { panningModel: 'HRTF', positionZ: -4, coneInnerAngle: 90 })
    globalThis.result = {
      errors,
      model: p.panningModel, distance: p.distanceModel, ref: p.refDistance, count: p.channelCount, mode: p.channelCountMode,
      same: ctx.listener === l, isNode: l instanceof AudioNode, forward: [l.forwardX.defaultValue, l.forwardY.defaultValue, l.forwardZ.defaultValue],
      up: l.upY.defaultValue, orientation: p.orientationX.defaultValue, q: [q.panningModel, q.coneInnerAngle],
      globals: [typeof PannerNode, typeof AudioListener],
    }
  `)
  assert.deepEqual(w.json('result'), {
    errors: ['RangeError', 'RangeError', 'RangeError', 'InvalidStateError', 'TypeError', 'NotSupportedError', 'NotSupportedError', 'none', 'TypeError', 'NotSupportedError'],
    model: 'HRTF', distance: 'linear', ref: 3, count: 1, mode: 'clamped-max',
    same: true, isNode: false, forward: [0, 0, -1], up: 1, orientation: 1, q: ['HRTF', 90],
    globals: ['function', 'function'],
  })
  const nodes = audio.named('createNode') as [number, number, number][]
  const panner = nodes.find((n) => n[2] === 8)![1]
  const listener = nodes.find((n) => n[2] === 9)![1]
  const source = nodes.find((n) => n[2] === 3)![1]
  const settings = (audio.named('setPanner') as unknown[][]).filter((c) => c[0] === panner)
  assert.deepEqual(settings.at(-1), [panner, true, 0, 3, 400, 0.6, 360, 360, 0.25])
  assert.deepEqual(settings[0], [panner, false, 1, 1, 10000, 1, 360, 360, 0])
  const automation = audio.named('automate') as number[][]
  assert.deepEqual(automation.filter((a) => a[0] === panner && a[2] === 0).map((a) => [a[1], a[3]]), [[0, 1], [1, 2], [2, 3]])
  assert.deepEqual(automation.filter((a) => a[0] === listener).map((a) => [a[1], a[3]]), [[3, 1], [4, 0], [5, 0], [6, 0], [7, 1], [8, 0], [0, 7]])
  assert.deepEqual(audio.named('connect'), [[source, panner, -1], [panner, (audio.named('createContext') as number[][])[0]![1], -1], [source, listener, 1]])
  w.close()
})

test('new Audio(src).play(): loads, plays, reports time, ends', async () => {
  const { web: w, audio } = web()
  w.run(`
    globalThis.events = []
    globalThis.a = new Audio(${JSON.stringify(WAV)})
    for (const type of ['loadstart', 'loadedmetadata', 'canplaythrough', 'play', 'playing', 'pause', 'ended', 'error', 'volumechange'])
      a.addEventListener(type, () => events.push(type))
    globalThis.played = a.play().then(() => 'ok', (e) => e.name)
  `)
  await w.wait(20)
  assert.equal(await w.run<Promise<string>>('played'), 'ok')
  const [[id]] = audio.named('openMedia') as [[number]]
  assert.deepEqual(audio.named('media').filter((m) => m[1] === 0), [[id, 0, 0]])
  assert.equal(w.run('a.duration'), 2)
  assert.equal(w.run('a.paused'), false)
  w.run('a.volume = 0.5; a.muted = true; a.currentTime = 1.25')
  assert.equal(w.run('a.currentTime'), 1.25)
  assert.deepEqual(audio.named('media').filter((m) => m[1] === 3).map((m) => m[2]), [1, 0.5, 0])
  audio.emit(1, id as number)
  await w.wait(5)
  assert.equal(w.run('a.ended'), true)
  assert.equal(w.run('a.paused'), true)
  assert.deepEqual(w.json<string[]>('events').filter((e) => e !== 'volumechange'), ['loadstart', 'play', 'loadedmetadata', 'canplaythrough', 'playing', 'pause', 'ended'])
  w.close()
})

test('pause() before the source is loaded rejects play() with AbortError; a bad source rejects NotSupportedError', async () => {
  const { web: w } = web()
  w.run(`
    globalThis.a = new Audio(${JSON.stringify(WAV)})
    globalThis.first = a.play().catch((e) => e.name)
    a.pause()
    globalThis.bad = new Audio('data:audio/wav;base64,AAAA')
    globalThis.badErrors = []
    bad.onerror = () => badErrors.push(bad.error.code)
    globalThis.second = bad.play().catch((e) => e.name)
  `)
  await w.wait(20)
  assert.equal(await w.run<Promise<string>>('first'), 'AbortError')
  assert.equal(await w.run<Promise<string>>('second'), 'NotSupportedError')
  assert.deepEqual(w.json('badErrors'), [4])
  assert.equal(w.run('document.createElement("audio").canPlayType("audio/mpeg")'), 'maybe')
  assert.equal(w.run('document.createElement("audio").canPlayType("audio/webm; codecs=opus")'), '')
  assert.equal(await w.run<Promise<string>>('document.createElement("video").play().catch((e) => e.name)'), 'NotSupportedError')
  w.close()
})

test('without native audio: no AudioContext, play() rejects NotSupportedError', async () => {
  const w = createWeb()
  assert.equal(w.run('typeof AudioContext'), 'undefined')
  assert.equal(await w.run<Promise<string>>(`new Audio(${JSON.stringify(WAV)}).play().catch((e) => e.name)`), 'NotSupportedError')
  w.close()
})

const LISTEN = (id: string) => `
  globalThis.events = []
  for (const type of ['loadstart', 'suspend', 'durationchange', 'resize', 'loadedmetadata', 'loadeddata', 'canplay', 'canplaythrough', 'play', 'playing', 'pause', 'error', 'emptied'])
    document.getElementById(${JSON.stringify(id)}).addEventListener(type, () => events.push(type))
`

test('a parsed <video src> loads by itself, and knows its size by loadedmetadata without a resize event', async () => {
  const { web: w, audio } = web()
  w.run(`document.body.innerHTML = '<video id="v" src="${WAV}"></video>'; ${LISTEN('v')}; globalThis.v = document.getElementById('v')`)
  await w.wait(20)
  const [[, node]] = audio.named('openVideo') as [[number, number]]
  assert.equal(node, w.internals.idOf(w.run('v')))
  assert.deepEqual(w.json('events'), ['loadstart', 'durationchange', 'loadedmetadata', 'loadeddata', 'canplay', 'canplaythrough'])
  assert.deepEqual(w.json('[v.videoWidth, v.videoHeight, v.readyState, v.duration]'), [64, 48, 4, 3])
  w.close()
})

test('a playing video shows a frame each animation frame; a new frame size fires resize', async () => {
  const { web: w, audio } = web()
  w.run(`document.body.innerHTML = '<video id="v" src="${WAV}"></video>'; ${LISTEN('v')}; globalThis.v = document.getElementById('v')`)
  await w.wait(20)
  w.run('globalThis.played = v.play().then(() => "ok", (e) => e.name)')
  assert.equal(await w.run<Promise<string>>('played'), 'ok')
  audio.presents.push(1, 2)
  w.frame()
  w.frame()
  await w.wait(5)
  assert.ok(audio.named('present').length >= 2)
  assert.deepEqual(w.json('[v.videoWidth, v.videoHeight, v.getVideoPlaybackQuality().totalVideoFrames]'), [96, 72, 3])
  assert.ok(w.json<string[]>('events').includes('resize'))
  w.run('v.removeAttribute("src"); v.load()')
  assert.deepEqual(w.json('[v.videoWidth, v.videoHeight, v.readyState]'), [0, 0, 0])
  assert.equal(audio.named('clearVideo').at(-1)?.[0], w.internals.idOf(w.run('v')))
  w.close()
})

test('preload=none: the element waits for play() before it fetches', async () => {
  const { web: w, audio } = web()
  w.run(`document.body.innerHTML = '<audio id="a" preload="none" src="${WAV}"></audio>'; ${LISTEN('a')}; globalThis.a = document.getElementById('a')`)
  await w.wait(20)
  assert.equal(audio.named('openMedia').length, 0)
  assert.deepEqual(w.json('events'), ['loadstart', 'suspend'])
  assert.equal(w.run('a.networkState'), 1)
  assert.equal(await w.run<Promise<string>>('a.play().then(() => "ok", (e) => e.name)'), 'ok')
  assert.equal(audio.named('openMedia').length, 1)
  w.close()
})

test('an <audio> of a packaged file is opened by its URL, to be read from disk as it plays', async () => {
  const { web: w, audio } = web()
  w.run(`document.body.innerHTML = '<audio id="a" src="/sounds/packaged.mp3"></audio>'; ${LISTEN('a')}; globalThis.a = document.getElementById('a')`)
  assert.equal(await w.run<Promise<string>>('a.play().then(() => "ok", (e) => e.name)'), 'ok')
  const opened = audio.named('openMedia')
  assert.equal(opened.length, 1)
  assert.match(String(opened[0]![1]), /\/sounds\/packaged\.mp3$/)
  assert.equal(w.run('a.duration'), 4600)
  assert.equal(w.run('a.error'), null)
  w.close()
})

test('a packaged file a page of another origin cannot play fails like any media of another origin, and one of its own keeps its reason', async () => {
  const { web: w } = web()
  w.run(`
    globalThis.played = {}
    for (const name of ['abroad', 'broken']) {
      const m = document.createElement('audio')
      m.id = name
      document.body.append(m)
      m.src = '/sounds/' + name + '.mp3'
      m.play().catch((e) => { played[name] = e.name + ': ' + e.message })
    }
  `)
  await w.wait(20)
  const seen = w.json<Record<string, [number, string, string]>>(`Object.fromEntries(['abroad', 'broken'].map((id) => {
    const e = document.getElementById(id).error
    return [id, [e?.code, e?.message, played[id]]]
  }))`)
  assert.deepEqual(seen.abroad, [2, 'Failed to fetch', 'NotSupportedError: The element has no supported sources: Failed to fetch'])
  assert.deepEqual(seen.broken?.slice(0, 2), [4, 'the media is not audio'])
  w.close()
})

test('a cloned or imported <video src> loads too; canPlayType knows the native containers', async () => {
  const { web: w, audio } = web()
  w.run(`
    const t = document.createElement('template')
    t.innerHTML = '<div><video src="${WAV}"></video></div>'
    document.body.append(document.importNode(t.content, true), t.content.firstChild.firstChild.cloneNode())
  `)
  await w.wait(20)
  assert.equal(audio.named('openVideo').length, 2)
  assert.deepEqual(w.json('["video/mp4", "video/mp4; codecs=avc1", "video/webm", "audio/mpeg"].map((t) => document.createElement("video").canPlayType(t))'), ['maybe', 'maybe', '', 'maybe'])
  w.close()
})

test('a playing media element taken out of the document pauses; moving it does not', async () => {
  const { web: w } = web()
  w.run(`document.body.innerHTML = '<div id="d"><video id="v" src="${WAV}"></video></div><p id="p"></p>'; ${LISTEN('v')}; globalThis.v = document.getElementById('v')`)
  await w.wait(20)
  assert.equal(await w.run<Promise<string>>('v.play().then(() => "ok", (e) => e.name)'), 'ok')
  w.run('document.getElementById("p").append(v)')
  await w.wait(5)
  assert.equal(w.run('v.paused'), false)
  w.run('v.remove()')
  await w.wait(5)
  assert.equal(w.run('v.paused'), true)
  assert.ok(w.json<string[]>('events').includes('pause'))
  w.close()
})

test('OfflineAudioContext: both constructor forms, its own sample rate, and the standard refusals', async () => {
  const { web: w, audio } = web()
  const result = w.json<{ a: unknown[]; b: unknown[]; errors: string[]; destinations: unknown[] }>(`(() => {
    const a = new OfflineAudioContext(2, 1000, 24000)
    const b = new OfflineAudioContext({ length: 300, sampleRate: 44100 })
    const errors = []
    for (const make of [
      () => new OfflineAudioContext(0, 10, 48000),
      () => new OfflineAudioContext(4, 10, 48000),
      () => new OfflineAudioContext(1, 0, 48000),
      () => new OfflineAudioContext(1, 10, 100),
      () => new OfflineAudioContext({ sampleRate: 48000 }),
      () => new OfflineAudioContext(1, 10),
      () => new OfflineAudioContext(2, 2 ** 27 + 1, 48000),
    ]) { try { make(); errors.push('none') } catch (e) { errors.push(e.name) } }
    const destination = (d) => [d.channelCount, d.channelCountMode, d.maxChannelCount]
    return { a: [a.length, a.sampleRate, a.state, a.currentTime, a instanceof BaseAudioContext], b: [b.length, b.sampleRate, b.state], errors, destinations: [destination(a.destination), destination(b.destination)] }
  })()`)
  assert.deepEqual(result.a, [1000, 24000, 'suspended', 1.5, true])
  assert.deepEqual(result.b, [300, 44100, 'suspended'])
  assert.deepEqual(result.destinations, [[2, 'explicit', 2], [1, 'explicit', 1]], 'the destination has the context\'s channels, explicitly')
  assert.deepEqual(result.errors, ['NotSupportedError', 'NotSupportedError', 'NotSupportedError', 'NotSupportedError', 'TypeError', 'TypeError', 'NotSupportedError'])
  assert.deepEqual(audio.named('createOfflineContext').map((c) => c.slice(2)), [[2, 1000, 24000], [1, 300, 44100]])
  assert.deepEqual(audio.named('createContext'), [])
})

test('OfflineAudioContext: startRendering resolves the rendered buffer, ends sources, closes, then fires complete', async () => {
  const { web: w, audio } = web()
  w.run(`
    globalThis.log = []
    const ctx = new OfflineAudioContext(1, 4800, 24000)
    const osc = ctx.createOscillator()
    osc.connect(ctx.destination)
    osc.onended = () => log.push('ended')
    ctx.onstatechange = () => log.push('state ' + ctx.state)
    ctx.oncomplete = (e) => log.push('complete ' + (e instanceof OfflineAudioCompletionEvent) + ' ' + (e.renderedBuffer === globalThis.rendered))
    osc.start()
    ctx.startRendering().then((buffer) => { globalThis.rendered = buffer; log.push('resolved ' + [buffer.length, buffer.sampleRate, buffer.numberOfChannels].join(',')) })
    ctx.startRendering().catch((e) => log.push('again ' + e.name))
  `)
  await w.wait(10)
  const log = w.json<string[]>('log')
  assert.ok(log.includes('again InvalidStateError'))
  assert.deepEqual(log.filter((l) => !l.startsWith('state') && !l.startsWith('again')), ['ended', 'resolved 4800,24000,1', 'complete true true'])
  assert.equal(log.filter((l) => l.startsWith('state')).length, 2, 'statechange to running, then to closed')
  assert.equal(w.run('rendered.getChannelData(0).length'), 4800)
  assert.equal(audio.named('startRendering').length, 1)
  assert.equal(w.json<string[]>('[ctx.state]')[0], 'closed')
  w.run('ctx.suspend(1).catch((e) => log.push("suspend " + e.name)); ctx.resume().catch((e) => log.push("resume " + e.name))')
  await w.wait(5)
  assert.deepEqual(w.json<string[]>('log').slice(-2), ['suspend NotSupportedError', 'resume InvalidStateError'])
})

test('decodeAudioData resamples to the rate of its context', async () => {
  const { web: w, audio } = web()
  w.run(`new OfflineAudioContext(1, 10, 22050).decodeAudioData(new Uint8Array([0x52, 1, 2]).buffer).catch(() => {})`)
  await w.wait(5)
  assert.deepEqual(audio.named('decode')[0]!.slice(2), [22050])
})


const MEDIA_NETWORK = `${NETWORK_MODEL};
(() => {
  const enc = new TextEncoder()
  globalThis.asked = []
  __acdeDom.installBackendTransport({
    port: 3000,
    request(to, method, path, headers, body, on, cookies, options) {
      const server = (url, method, headers) => {
        asked.push([new URL(url).pathname, options?.mode ?? '', options?.destination ?? '', options?.credentials ?? '', Object.fromEntries(headers).origin ?? null, options?.consumer ?? null])
        const p = new URL(url).pathname
        const acao = p.startsWith('/open') ? [['access-control-allow-origin', '*']] : []
        if (p.endsWith('.mp4')) return { status: 200, headers: [...acao, ['content-type', 'video/mp4']], chunks: ['R-video'] }
        return null
      }
      const events = []
      if (typeof to === 'string') __runtimeNetwork(to, method, headers, body, options, server, (event) => events.push(event))
      else if (path.endsWith('/hop.mp4')) events.push({ type: 'head', status: 302, statusText: 'Found', headers: [['location', 'https://media.example.com/open.mp4?hop']] }, { type: 'end' })
      else events.push({ type: 'head', status: 200, statusText: 'OK', headers: [['content-type', 'video/mp4']] }, { type: 'chunk', data: enc.encode('R-own') }, { type: 'end' })
      setTimeout(() => { for (const event of events) on(event) }, 1)
      return asked.length + 1
    },
    abort() {},
    websocket() { throw new Error('no') },
    send() {},
    close() {},
  })
})()`

test('a video of another origin loads no-cors and reaches the runtime held, as tainted; crossorigin makes it a CORS load it may read', async () => {
  const { web: w, audio } = web()
  w.run(MEDIA_NETWORK)
  const cases: [string, string, string | null][] = [
    ['xo', 'https://media.example.com/clip.mp4', null],
    ['xo_acao_noattr', 'https://media.example.com/open.mp4', null],
    ['xo_acao_anon', 'https://media.example.com/open.mp4?anon', 'anonymous'],
    ['xo_anon_no_acao', 'https://media.example.com/clip.mp4?anon', 'anonymous'],
    ['same', 'http://acde.local/api/own.mp4', null],
    ['same_redir_to_xo', 'http://acde.local/api/hop.mp4', null],
  ]
  for (const [id, src, cors] of cases) {
    w.run(`{ const v = document.createElement('video'); v.id = ${JSON.stringify(id)}; ${cors ? `v.crossOrigin = ${JSON.stringify(cors)};` : ''} v.src = ${JSON.stringify(src)}; document.body.append(v) }`)
  }
  w.run(`{ const v = document.createElement('video'); v.id = 'data'; v.src = 'data:video/mp4;base64,' + btoa('R-data'); document.body.append(v) }`)
  w.run(`{ const v = document.createElement('video'); v.id = 'blob'; v.src = URL.createObjectURL(new Blob(['R-blob!'], { type: 'video/mp4' })); document.body.append(v) }`)
  await w.wait(40)
  const opened = new Map(audio.named('openVideo').map(([, node, body, opaque]) => [node as number, [body, opaque]]))
  const of = (id: string) => opened.get(w.internals.idOf(w.run(`document.getElementById(${JSON.stringify(id)})`))) ?? null
  assert.deepEqual(of('xo'), ['held', true], 'the bytes stay in the runtime and the video is tainted there')
  assert.deepEqual(of('xo_acao_noattr'), ['held', true], 'without crossorigin the request is no-cors, whatever the server allows')
  assert.deepEqual(of('xo_acao_anon'), [7, false], 'a CORS load the server allows is readable')
  assert.equal(of('xo_anon_no_acao'), null, 'a CORS load the server does not allow fails')
  assert.deepEqual(of('same'), [5, false])
  assert.deepEqual(of('same_redir_to_xo'), ['held', true], 'a same-origin URL that redirects to another origin is tainted')
  assert.deepEqual(of('data'), [6, false], 'a data: URL is the page\'s own')
  assert.deepEqual(of('blob'), [7, false], 'so is a blob: URL the page made')
  assert.deepEqual(w.json('[xo_anon_no_acao.error?.code, xo.error]'), [2, null])
  const asked = w.json<[string, string, string, string, string | null, number | null][]>('asked')
  const xo = w.internals.idOf(w.run('xo'))
  assert.deepEqual(asked.find(([path]) => path === '/clip.mp4'), ['/clip.mp4', 'no-cors', 'video', 'include', null, xo], 'bound to the element that asked')
  assert.deepEqual(asked.find(([path, mode]) => path === '/open.mp4' && mode === 'cors')?.slice(0, 5), ['/open.mp4', 'cors', 'video', 'same-origin', 'http://acde.local'])
  w.close()
})

test('a media resource of another origin fails the same way whether it was blocked, cut short or too big to hold', async () => {
  const { web: w, audio } = web()
  w.run(MEDIA_NETWORK)
  const ids = ['cut', 'big', 'blocked', 'audio_cut', 'audio_big', 'audio_blocked']
  w.run(`for (const id of ${JSON.stringify(ids)}) { const m = document.createElement(id.startsWith('audio') ? 'audio' : 'video'); m.id = id; document.body.append(m) }`)
  const node = (id: string) => w.internals.idOf(w.run(`document.getElementById(${JSON.stringify(id)})`)) as number
  const failing = new Map<number, () => Promise<never>>([
    [node('cut'), () => Promise.reject(new Error('the media response ended at byte 5 of 9'))],
    [node('big'), () => { throw new Error('the page already buffers 512 MiB of responses') }],
    [node('audio_cut'), () => Promise.reject(new Error('the audio response ended at byte 5 of 9'))],
    [node('audio_big'), () => { throw new Error('an <audio> file of another origin may be at most 64 MiB') }],
  ])
  const native = audio.native as unknown as Record<string, unknown>
  for (const name of ['openVideo', 'openMedia']) {
    const given = native[name] as (...args: unknown[]) => unknown
    native[name] = (id: number, node: number, body: unknown, ...rest: unknown[]) => (typeof body === 'number' ? failing.get(node)?.() : undefined) ?? given(id, node, body, ...rest)
  }
  w.run(`
    globalThis.played = {}
    for (const id of ${JSON.stringify(ids)}) {
      const m = document.getElementById(id)
      m.src = id.endsWith('blocked') ? 'https://media.example.com/page.html?' + id : 'https://media.example.com/clip.mp4?' + id
      m.play().catch((e) => { played[id] = e.name + ': ' + e.message })
    }
  `)
  await w.wait(40)
  const seen = w.json<Record<string, [number, string, string]>>(`Object.fromEntries(${JSON.stringify(ids)}.map((id) => {
    const e = document.getElementById(id).error
    return [id, [e?.code, e?.message, played[id]]]
  }))`)
  const one = seen.blocked
  assert.deepEqual(one, [2, 'Failed to fetch', 'NotSupportedError: The element has no supported sources: Failed to fetch'])
  for (const id of ids) assert.deepEqual(seen[id], one, id)
  assert.equal(audio.named('openVideo').length + audio.named('openMedia').length, 0, 'the failing opens were the substitutes, not the recorded ones')
  w.close()
})
