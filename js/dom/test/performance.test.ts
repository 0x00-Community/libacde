import assert from 'node:assert/strict'
import { test } from 'node:test'
import { page } from './harness.ts'

test('a PerformanceObserver gets marks and measures in a task, not synchronously', async () => {
  using web = await page()
  web.run(`
    globalThis.seen = []
    globalThis.observer = new PerformanceObserver((list, observer) => {
      seen.push({ names: list.getEntries().map((e) => e.name), same: observer === globalThis.observer, marks: list.getEntriesByType('mark').length })
    })
    observer.observe({ entryTypes: ['mark', 'measure'] })
    performance.mark('a')
    performance.mark('b')
    performance.measure('a to b', 'a', 'b')
    globalThis.sync = seen.length
  `)
  assert.equal(web.run('sync'), 0)
  await web.wait(0)
  assert.deepEqual(web.json('seen'), [{ names: ['a', 'a to b', 'b'], same: true, marks: 2 }])
})

test('observe() checks its options as Chrome does', async () => {
  using web = await page()
  const errors = web.json<string[]>(`(() => {
    const o = new PerformanceObserver(() => {})
    const out = []
    for (const options of [{}, { entryTypes: ['mark'], type: 'mark' }, { entryTypes: ['mark'], buffered: true }]) {
      try { o.observe(options) } catch (e) { out.push(e.name) }
    }
    o.observe({ type: 'mark' })
    try { o.observe({ entryTypes: ['mark'] }) } catch (e) { out.push(e.name) }
    try { new PerformanceObserver() } catch (e) { out.push(e.name) }
    return out
  })()`)
  assert.deepEqual(errors, ['TypeError', 'TypeError', 'TypeError', 'InvalidModificationError', 'TypeError'])
  assert.deepEqual(web.json('PerformanceObserver.supportedEntryTypes'), ['mark', 'measure', 'navigation', 'paint'])
})

test('buffered: true hands over the entries of that type already recorded; takeRecords and disconnect empty the queue', async () => {
  using web = await page()
  web.run(`
    performance.mark('early')
    globalThis.got = []
    const o = new PerformanceObserver((list) => got.push(...list.getEntries().map((e) => e.name)))
    o.observe({ type: 'mark', buffered: true })
    globalThis.taken = (() => { performance.mark('taken'); return o.takeRecords().map((e) => e.name) })()
    globalThis.o2 = new PerformanceObserver(() => got.push('never'))
    o2.observe({ type: 'mark' })
    performance.mark('dropped')
    o2.disconnect()
  `)
  await web.wait(0)
  assert.deepEqual(web.json('taken'), ['early', 'taken'])
  assert.deepEqual(web.json('got'), ['dropped'])
})

test('the page load is one navigation entry, and performance.timing and performance.navigation follow it', async () => {
  using web = await page('<!doctype html><html><body><script>globalThis.during = performance.getEntriesByType("navigation")[0].loadEventEnd</script></body></html>')
  const n = web.json<Record<string, number | string>>('performance.getEntriesByType("navigation")[0].toJSON()')
  assert.equal(n['entryType'], 'navigation')
  assert.equal(n['initiatorType'], 'navigation')
  assert.equal(n['type'], 'navigate')
  assert.equal(n['startTime'], 0)
  const order = ['responseEnd', 'domInteractive', 'domContentLoadedEventStart', 'domContentLoadedEventEnd', 'domComplete', 'loadEventStart', 'loadEventEnd']
  for (let i = 1; i < order.length; i++) assert.ok(Number(n[order[i]!]) >= Number(n[order[i - 1]!]), `${order[i]} after ${order[i - 1]}`)
  assert.ok(Number(n['loadEventEnd']) > 0)
  assert.equal(n['duration'], n['loadEventEnd'])
  assert.equal(web.run('during'), 0, 'the entry exists while the page loads, its load event not reached yet')
  assert.equal(web.run('performance.getEntries()[0].entryType'), 'navigation', 'getEntries is in start-time order')
  assert.ok(web.run<number>('performance.timing.loadEventEnd') >= web.run<number>('performance.timing.navigationStart'))
  assert.equal(web.run('performance.timing.unloadEventStart'), 0)
  assert.equal(web.run('performance.navigation.type'), 0)
  assert.equal(web.run('PerformanceNavigation.TYPE_RELOAD'), 1)
  assert.ok(web.run<number>('performance.measure("load", "domContentLoadedEventEnd", "loadEventEnd").duration') >= 0)
})

test('first-paint and first-contentful-paint come with the first frame that paints text', async () => {
  using web = await page('<!doctype html><html><body><p id=p>   </p></body></html>')
  const text = () => web.internals.idOf(web.run('document.getElementById("p").firstChild'))
  web.dom.boxes.set(text(), { x: 0, y: 0, width: 40, height: 16 })
  web.frame()
  assert.deepEqual(web.json('performance.getEntriesByType("paint").map((e) => e.name)'), [], 'whitespace is not contentful')
  web.run('document.getElementById("p").textContent = "Hello"')
  web.dom.boxes.set(text(), { x: 0, y: 0, width: 40, height: 16 })
  web.frame(50)
  const paints = web.json<{ name: string; entryType: string; startTime: number }[]>('performance.getEntriesByType("paint").map((e) => e.toJSON())')
  assert.deepEqual(paints.map((p) => p.name), ['first-paint', 'first-contentful-paint'])
  assert.ok(paints.every((p) => p.entryType === 'paint' && p.startTime === paints[0]!.startTime))
  web.run('document.getElementById("p").textContent = "again"')
  web.frame(60)
  assert.equal(web.run('performance.getEntriesByType("paint").length'), 2, 'each is recorded once')
})

test('a coloured body background is a first paint without content', async () => {
  using web = await page('<!doctype html><html><body style="background-color: rgb(0, 128, 0)"></body></html>')
  web.frame()
  assert.deepEqual(web.json('performance.getEntriesByType("paint").map((e) => e.name)'), ['first-paint'])
})

test('hidden text is not contentful', async () => {
  using web = await page('<!doctype html><html><body><p style="visibility: hidden">Hello</p><p style="opacity: 0">Hi</p></body></html>')
  for (const i of [0, 1]) web.dom.boxes.set(web.internals.idOf(web.run(`document.querySelectorAll("p")[${i}].firstChild`)), { x: 0, y: 0, width: 40, height: 16 })
  web.frame()
  assert.deepEqual(web.json('performance.getEntriesByType("paint").map((e) => e.name)'), [])
})

test('a page with nothing contentful is not walked again each frame while its DOM stays the same', async () => {
  using web = await page(`<!doctype html><html><body>${'<div class=spin></div>'.repeat(200)}</body></html>`)
  web.frame()
  const before = web.dom.calls.get('computedStyle') ?? 0
  for (let i = 0; i < 5; i++) web.frame()
  assert.equal((web.dom.calls.get('computedStyle') ?? 0) - before, 0, 'no style reads for an unchanged DOM')
  assert.deepEqual(web.json('performance.getEntriesByType("paint")'), [])
})

test('contentful text past the per-frame budget is found on a later frame', async () => {
  using web = await page(`<!doctype html><html><body>${'<div></div>'.repeat(3500)}<p id=p>Late</p></body></html>`)
  web.dom.boxes.set(web.internals.idOf(web.run('document.getElementById("p").firstChild')), { x: 0, y: 0, width: 40, height: 16 })
  web.frame()
  assert.equal(web.run('performance.getEntriesByType("paint").length'), 0, 'not within the first 3000 nodes')
  web.frame()
  web.frame()
  assert.deepEqual(web.json('performance.getEntriesByType("paint").map((e) => e.name)'), ['first-paint', 'first-contentful-paint'])
})
