import assert from 'node:assert/strict'
import { test } from 'node:test'
import { page, type Web } from './harness.ts'

const START = Date.UTC(2026, 0, 2, 3, 4, 5)

async function clocked(): Promise<Web> {
  const web = await page()
  web.run(`globalThis.__log = []
    globalThis.__at = (label) => __log.push([label, Date.now() - ${START}])`)
  return web
}

const log = (web: Web) => web.json<[string, number][]>('__log.splice(0)')
const clock = (web: Web, request: object) => web.internals.clock(request as never)

test('clock: install sets Date; paused, fastForward fires each due timer once at the new time', async () => {
  using web = await clocked()
  const before = web.run<number>('setTimeout(() => __at("made before install"), 60_000)')
  assert.ok(before > 0)
  await clock(web, { action: 'install', time: START })
  await clock(web, { action: 'pauseAt', time: START + 1000 })
  web.run(`setTimeout(() => __at("timeout 5s"), 5000)
    setInterval(() => __at("every 2s"), 2000)
    __at("now")`)
  assert.deepEqual(log(web), [['now', 1000]])
  assert.equal(web.run('new Date().getTime()'), START + 1000)
  assert.equal(web.run('typeof Date()'), 'string')
  assert.ok(web.run<boolean>('new Date(0) instanceof Date && new Date(0).getTime() === 0'))
  const state = await clock(web, { action: 'fastForward', ms: 60_000 })
  assert.deepEqual(log(web), [['every 2s', 61_000], ['timeout 5s', 61_000], ['made before install', 61_000]], 'once each, at the new time')
  assert.equal(state.paused, true)
  assert.equal(state.now, START + 61_000)
})

test('clock: runFor fires timers in order at their own times, intervals every time', async () => {
  using web = await clocked()
  await clock(web, { action: 'install', time: START })
  await clock(web, { action: 'pauseAt', time: START })
  web.run(`setInterval(() => __at("tick"), 1000)
    setTimeout(() => { __at("late"); Promise.resolve().then(() => __at("microtask")) }, 2500)
    const t = performance.now()
    globalThis.__perf = () => performance.now() - t`)
  await clock(web, { action: 'runFor', ms: 3000 })
  assert.deepEqual(log(web), [['tick', 1000], ['tick', 2000], ['late', 2500], ['microtask', 2500], ['tick', 3000]])
  assert.equal(web.run('__perf()'), 3000, 'performance.now moves with it')
})

test('clock: resume lets time flow again; setFixedTime pins Date; setSystemTime moves Date only', async () => {
  using web = await clocked()
  await clock(web, { action: 'install', time: START })
  await clock(web, { action: 'pauseAt', time: START + 10 })
  web.run('setTimeout(() => __at("soon"), 30)')
  await web.wait(80)
  assert.deepEqual(log(web), [], 'paused: nothing fires on its own')
  await clock(web, { action: 'resume' })
  await web.wait(150)
  assert.equal(log(web)[0]?.[0], 'soon')
  await clock(web, { action: 'setFixedTime', time: START + 5 })
  await web.wait(20)
  assert.equal(web.run('Date.now()'), START + 5)
  await clock(web, { action: 'setSystemTime', time: START + 86_400_000 })
  assert.ok(web.run<number>('Date.now()') >= START + 86_400_000)
  assert.equal(web.run<string>('new Intl.DateTimeFormat("en-US", { timeZone: "UTC", day: "numeric", month: "numeric" }).format()'), '1/3')
})

test('clock: mistakes are explained', async () => {
  using web = await clocked()
  await assert.rejects(async () => clock(web, { action: 'runFor', ms: 10 }), /install it first/)
  await clock(web, { action: 'install' })
  assert.throws(() => clock(web, { action: 'install' }), /already installed/)
  await assert.rejects(async () => clock(web, { action: 'runFor', ms: -1 }), /not a duration/)
  const paused = await clock(web, { action: 'pauseAt', time: START - 1000 })
  assert.equal(paused.now, START - 1000, 'a time already passed: paused there, performance.now still monotonic')
})

const pause = (ms: number) => new Promise((done) => setTimeout(done, ms))

test('lifecycle: a suspended page has its timers held back to once a second, a frozen one none, and resume runs what is due', async () => {
  using web = await page()
  web.run('globalThis.__fired = []')
  const fired = () => web.json<string[]>('__fired')
  web.internals.setLifecycle('throttled')
  web.run('setTimeout(() => __fired.push("throttled"), 10)')
  await pause(120)
  assert.deepEqual(fired(), [], 'a 10 ms timer waits for the throttle')
  web.internals.setLifecycle('frozen')
  web.run('setTimeout(() => __fired.push("frozen"), 10)')
  await pause(120)
  assert.deepEqual(fired(), [], 'nothing runs while frozen')
  web.internals.setLifecycle('running')
  await pause(60)
  assert.deepEqual(fired().sort(), ['frozen', 'throttled'], 'resumed, the overdue timers run at once')
})

test('lifecycle: a suspended page runs no animation frames until it resumes', async () => {
  using web = await page()
  web.run('globalThis.__frames = 0; requestAnimationFrame(() => __frames++)')
  web.internals.setLifecycle('throttled')
  web.frame()
  assert.equal(web.run('__frames'), 0)
  web.internals.setLifecycle('running')
  web.frame()
  assert.equal(web.run('__frames'), 1)
})

test('performance.measure: marks and options as User Timing converts them, with its errors', async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  const seen = web.json(`(() => {
    const error = (f) => { try { f(); return 'none' } catch (e) { return e.name } }
    performance.mark('a', { startTime: 10 })
    performance.mark('b', { startTime: 30 })
    const pick = (m) => [m.startTime, m.duration]
    return {
      marks: pick(performance.measure('m1', 'a', 'b')),
      options: pick(performance.measure('m2', { start: 'a', duration: 5 })),
      fromEnd: pick(performance.measure('m3', { end: 'b', duration: 5 })),
      navigation: performance.measure('m4', 'navigationStart', 'a').startTime,
      unknown: error(() => performance.measure('m5', 'nope')),
      timing: error(() => performance.measure('m6', 'unloadEventStart')),
      reached: performance.measure('m6b', 'domComplete').startTime > 0,
      markTiming: error(() => performance.mark('fetchStart')),
      negative: error(() => performance.mark('c', { startTime: -1 })),
      endMark: error(() => performance.measure('m7', { start: 'a' }, 'b')),
      noEnds: error(() => performance.measure('m8', { duration: 5 })),
      allThree: error(() => performance.measure('m9', { start: 'a', end: 'b', duration: 5 })),
    }
  })()`)
  assert.deepEqual(seen, {
    marks: [10, 20], options: [10, 5], fromEnd: [25, 5], navigation: 0, unknown: 'SyntaxError', timing: 'InvalidAccessError', reached: true,
    markTiming: 'SyntaxError', negative: 'TypeError', endMark: 'TypeError', noEnds: 'TypeError', allThree: 'TypeError',
  })
})
