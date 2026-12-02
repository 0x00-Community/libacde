import assert from 'node:assert/strict'
import { test } from 'node:test'
import { DesktopPanels } from '../../src/panels.ts'
import type { LauncherShell } from '../../src/shell.ts'

function desktop() {
  const calls: unknown[][] = []
  const shell = {
    anchors: true,
    grant: (options: unknown) => {
      calls.push(['grant', options])
      return { window: 1108, token: 1n }
    },
    place: (...args: unknown[]) => void calls.push(['place', ...args]),
    hide: (...args: unknown[]) => void calls.push(['hide', ...args]),
    reanchor: (...args: unknown[]) => void calls.push(['reanchor', ...args]),
    release: (...args: unknown[]) => void calls.push(['release', ...args]),
  } as unknown as LauncherShell
  return { panels: new DesktopPanels(shell), calls }
}

const anchor = { window: 9, x: 0, y: 0, width: 1280, height: 0, edge: 'bottom', align: 'center', adjust: ['slide'], visible: [24, 24, 360, 112] }

test('an anchored panel is aimed at where the compositor placed it, not where the page asked', () => {
  const { panels } = desktop()
  panels.call('open', [[394, 0, 630, 226], anchor])
  assert.deepEqual(panels.rows().map((r) => [r.window, r.x, r.y, r.width, r.height]), [[1108, 394, 0, 630, 226]])
  assert.equal(panels.placed({ type: 'panelplaced', code: 487, window: 1108, x: 325, y: 34, width: 630, height: 226 }), true)
  assert.deepEqual(panels.rows().map((r) => [r.window, r.x, r.y, r.width, r.height]), [[1108, 325, 34, 630, 226]])
  panels.call('place', [1108, [394, 0, 640, 230]])
  assert.deepEqual(panels.rows()[0]!.y, 34, 'the placed position stands until the compositor places it again')
})

test('a panelplaced event for no panel of this desktop is consumed and changes nothing; other events are not', () => {
  const { panels } = desktop()
  panels.call('open', [[0, 0, 100, 50]])
  assert.equal(panels.placed({ type: 'panelplaced', code: 7, window: 9, x: 1, y: 2, width: 3, height: 4 }), true)
  assert.equal(panels.placed({ type: 'panelplaced', code: 1108, x: 1, y: 2, width: 3, height: 4 }), true, 'code is the page\'s panel id, not the window')
  assert.equal(panels.placed({ type: 'window', window: 1108 }), false)
  assert.deepEqual(panels.rows().map((r) => [r.x, r.y, r.width, r.height]), [[0, 0, 100, 50]])
})

test('the shell\'s own rows of a placed panel take the placed rect and keep the asked one beside it', () => {
  const { panels } = desktop()
  panels.call('open', [[394, 0, 630, 226], anchor])
  panels.placed({ type: 'panelplaced', code: 487, window: 1108, x: 394, y: 34, width: 630, height: 226 })
  const native = [{ id: 1108, window: 1108, canvas: 0, mode: 'pinned', x: 394, y: 0, width: 630, height: 226, z: 3, focus: false }]
  const [row] = panels.over(native)
  assert.deepEqual([row!.x, row!.y, row!.z, row!.asked], [394, 34, 3, [394, 0, 630, 226]])
  assert.deepEqual(panels.over([{ ...native[0]!, id: 5, window: 5 }])[0]!.asked, undefined)
})
