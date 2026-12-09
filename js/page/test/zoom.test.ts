import assert from 'node:assert/strict'
import { test } from 'node:test'
import { ShellInput } from '../src/keys.ts'
import type { NativeSurface } from '../src/native.ts'
import { PageZoom, zoomedSurface } from '../src/zoom.ts'

test('a zoom from 25% to 500%, as browsers allow; not a positive number is a RangeError', () => {
  assert.equal(PageZoom.clamp(0.8), 0.8)
  assert.equal(PageZoom.clamp(0.1), 0.25)
  assert.equal(PageZoom.clamp(9), 5)
  for (const bad of [0, -1, Number.NaN, Number.POSITIVE_INFINITY]) assert.throws(() => PageZoom.clamp(bad), RangeError)
})

test('with the page zoomed, window pixels from the host become CSS pixels: pointer, wheel, drops, title bar', () => {
  const hits: [number, number][] = []
  const input = new ShellInput((x, y) => (hits.push([x, y]), 7), 2)
  input.zoom = 2
  const down = input.normalize({ type: 'pointerdown', x: 100, y: 40, button: 272 })
  assert.ok(down?.type === 'pointerdown')
  assert.deepEqual([down.x, down.y], [50, 20])
  assert.deepEqual(hits.at(-1), [50, 20])
  const move = input.normalize({ type: 'pointermove', x: 10, y: 10, deltaX: 8, deltaY: -4 })
  assert.ok(move?.type === 'pointermove')
  assert.deepEqual(move.movement, [4, -2])
  const wheel = input.normalize({ type: 'wheel', x: 20, y: 20, deltaX: 0, deltaY: 120 })
  assert.ok(wheel?.type === 'wheel')
  assert.deepEqual([wheel.x, wheel.deltaY], [10, 60])
  const drop = input.normalize({ type: 'dnddrop', x: 30, y: 60, data: {}, files: [] })
  assert.ok(drop?.type === 'dnddrop')
  assert.deepEqual([drop.x, drop.y], [15, 30])
  const bar = input.normalize({ type: 'titlebararea', x: 80, y: 0, width: 400, height: 28 })
  assert.ok(bar?.type === 'titlebararea')
  assert.deepEqual(bar.area, [40, 0, 200, 14])
  const resize = input.normalize({ type: 'resize', width: 1600, height: 1200, scale: 2 })
  assert.ok(resize?.type === 'resize')
  assert.deepEqual([resize.width, resize.height], [1600, 1200])
})

test('rectangles the page hands the host go out in window pixels', () => {
  const calls: unknown[][] = []
  const record = (name: string) => (...args: unknown[]) => void calls.push([name, ...args])
  const surface = {
    setImeArea: record('ime'), setTextInput: record('text'), setGrabHint: record('grab'), setBackdrop: record('backdrop'), setTitle: record('title'),
  } as unknown as NativeSurface
  const zoom = new PageZoom()
  const zoomed = zoomedSurface(surface, zoom)
  zoomed.setImeArea!(10, 20, 2, 16)
  zoom.factor = 1.5
  zoomed.setImeArea!(10, 20, 2, 16)
  zoomed.setTextInput!('ab', 1, 1, 0, 0, 10, 20, 2, 16)
  zoomed.setTextInput!()
  zoomed.setGrabHint(0, 0, 100, 30, 0)
  zoomed.setBackdrop(4, 4, 40, 20, 8, 10, 1.2, 1, 0)
  zoomed.setTitle('t')
  assert.deepEqual(calls, [
    ['ime', 10, 20, 2, 16],
    ['ime', 15, 30, 3, 24],
    ['text', 'ab', 1, 1, 0, 0, 15, 30, 3, 24],
    ['text'],
    ['grab', 0, 0, 150, 45, 0],
    ['backdrop', 6, 6, 60, 30, 12, 15, 1.2, 1, 0],
    ['title', 't'],
  ])
})

test('pointer events for an iframe are hit-tested in the parent page\'s CSS pixels when the page is zoomed', async () => {
  const { FrameInput } = await import('../src/iframe/input.ts')
  const seen: [number, number][] = []
  const page = { input: { elementAt: (_t: unknown, x: number, y: number) => (seen.push([x, y]), null), leave: () => {} }, document: { activeElement: null } }
  const zoom = new PageZoom()
  zoom.factor = 2
  const input = FrameInput.of(page as never, { input: () => {} } as never, zoom)!
  input.take({ type: 'pointermove', x: 40, y: 20 })
  zoom.factor = 1
  input.take({ type: 'pointermove', x: 40, y: 20 })
  assert.deepEqual(seen, [[20, 10], [40, 20]])
})

test('input the parent passes to an iframe counts as a user activation in that frame: a pointer press or a key other than Escape', async () => {
  const { FrameInput } = await import('../src/iframe/input.ts')
  const { keycodeOf } = await import('../src/keys.ts')
  const frame = { focus: () => {} }
  const activated: number[] = []
  const passed: string[] = []
  const page = { input: { elementAt: () => frame, leave: () => {} }, document: { activeElement: frame } }
  const native = { input: (_frame: number, event: { type: string }) => void passed.push(event.type) }
  const lookup = { of: (element: unknown) => (element === frame ? 7 : null), activated: (id: number) => void activated.push(id) }
  const input = new FrameInput(page as never, native as never, new PageZoom(), lookup)
  input.take({ type: 'pointermove', x: 1, y: 1 })
  assert.deepEqual(activated, [])
  input.take({ type: 'pointerdown', x: 1, y: 1 })
  input.take({ type: 'pointerup', x: 1, y: 1 })
  assert.deepEqual(activated, [7])
  input.take({ type: 'keydown', code: keycodeOf('Escape')! })
  input.take({ type: 'keyup', key: 'a', code: keycodeOf('KeyA')! })
  assert.deepEqual(activated, [7])
  input.take({ type: 'keydown', key: 'a', code: keycodeOf('KeyA')! })
  assert.deepEqual(activated, [7, 7])
  assert.deepEqual(passed, ['pointermove', 'pointerdown', 'pointerup', 'keydown', 'keyup', 'keydown'])
})
