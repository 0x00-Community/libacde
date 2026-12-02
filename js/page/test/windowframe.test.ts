import assert from 'node:assert/strict'
import { test } from 'node:test'
import type { FrameChoice } from '../src/contract.ts'
import { WindowSelf } from '../src/remote.ts'
import { Rpc } from '../src/rpc.ts'
import { WindowFrames, type FrameArgs } from '../src/windowframe.ts'

function framed(titlebar = 40, initial = WindowFrames.of(true)) {
  const calls: FrameArgs[] = []
  const changes: FrameChoice[] = []
  const surface = {
    setFrame: (...args: FrameArgs) => {
      calls.push(args)
      return [0, args[0] === 1 ? titlebar : 0] as const
    },
  }
  const frames = new WindowFrames(surface, titlebar, initial, (choice) => void changes.push(choice))
  const self = new WindowSelf(new Rpc(() => {}), surface as never, {} as never, null, WindowSelf.output(800, 600, 1), undefined, frames)
  return { calls, changes, self }
}

test('a window changes its frame through its surface and remembers the choice', () => {
  const { calls, changes, self } = framed()
  assert.equal(self.frame, true)
  self.api.setFrame('overlay', { height: 35.4, color: '#1f1f1f', symbolColor: 'rgb(255, 255, 255)', position: { x: 15, y: 17 } })
  self.api.setFrame(false)
  self.api.setFrame('overlay', { visible: 'hover', titlebarArea: false })
  self.api.setFrame(true)
  assert.deepEqual(calls, [
    [2, 35, 0, 0x1f1f1fff, 0xffffffff, 15, 17, true],
    [0, 40, 0, -1, -1, NaN, NaN, true],
    [2, 40, 1, -1, -1, NaN, NaN, false],
    [1, 40, 0, -1, -1, NaN, NaN, true],
  ])
  assert.equal(self.frame, true)
  assert.deepEqual(changes[0], { frame: 'overlay', height: 35, shown: 'always', color: 0x1f1f1fff, symbol: 0xffffffff, position: [15, 17], area: true })
  assert.equal(changes.length, 4)
})

test('a bad frame or bad controls throw before anything changes', () => {
  const { calls, self } = framed()
  assert.throws(() => self.api.setFrame('hidden' as never), /frame is true, false or 'overlay'/)
  assert.throws(() => self.api.setFrame('overlay', { height: 8 }), /controls.height is a number from 16 to 128/)
  assert.throws(() => self.api.setFrame('overlay', { color: 'teal' }), /controls.color is not a color/)
  assert.throws(() => self.api.setFrame('overlay', { visible: 'always' as never }), /controls.visible is true, false or 'hover'/)
  assert.throws(() => self.api.setFrame('overlay', { position: { x: 1 } as never }), /controls.position is \{x, y\}/)
  assert.throws(() => self.api.setFrame('overlay', { inset: 3 } as never), /controls has no inset/)
  assert.deepEqual(calls, [])
  assert.equal(self.frame, true)
})

test('a window without a frame surface says so', () => {
  const frames = new WindowFrames({}, 32, WindowFrames.of(true), () => {})
  assert.throws(() => frames.set(false), { name: 'NotSupportedError' })
})

test('a kept choice comes back as it was chosen, and nonsense is dropped', () => {
  const choice = WindowFrames.parse('overlay', { height: 30, color: '#102030', visible: false, position: { x: 12, y: 14 }, titlebarArea: true })
  assert.equal(typeof choice, 'object')
  assert.deepEqual(WindowFrames.kept(JSON.parse(JSON.stringify(choice))), choice)
  assert.equal(WindowFrames.kept({ frame: 'sideways' }), null)
  assert.equal(WindowFrames.kept(null), null)
})

test('only a title bar moves the page down', () => {
  assert.equal(WindowFrames.offset(WindowFrames.of(true), 40), 40)
  assert.equal(WindowFrames.offset(WindowFrames.of('overlay'), 40), 0)
  assert.equal(WindowFrames.offset(WindowFrames.of(false), 40), 0)
  assert.deepEqual(WindowFrames.args(WindowFrames.of(false), 40).slice(0, 2), [0, 40])
})

test('hostControls follows the host window when its title bar comes or goes', () => {
  const self = new WindowSelf(new Rpc(() => {}), { hostControls: true } as never, {} as never, null, WindowSelf.output(800, 600, 1))
  const heard: unknown[] = []
  self.api.on('hostcontrols', (on) => void heard.push(on))
  assert.equal(self.hostControls, true)
  self.hostControlsChanged(false)
  self.hostControlsChanged(false)
  assert.equal(self.hostControls, false)
  self.hostControlsChanged(true)
  assert.deepEqual(heard, [false, true])
})
