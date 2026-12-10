import assert from 'node:assert/strict'
import { test } from 'node:test'
import { bindHost } from '../../../dom/src/core/host.ts'
import { page } from '../../../dom/test/harness.ts'
import { MockHost } from '../../../dom/test/mock/host.ts'
import { TextEntry } from '../../src/text.ts'

bindHost({}, new MockHost())

test('keys that reach the page while the input method composes say isComposing and keep their keyCode, as in Chrome', async () => {
  using web = await page('<!doctype html><html><body><textarea id="t"></textarea></body></html>')
  const entry = new TextEntry(web.internals, web.dom as never)
  web.run(`const t = document.getElementById('t'); t.focus(); globalThis.log = []
    for (const type of ['keydown', 'keypress', 'keyup', 'compositionstart', 'compositionend'])
      t.addEventListener(type, (e) => log.push([type, e.key ?? e.data, e.keyCode ?? '', e.isComposing ?? ''].join('|')))`)
  const input = web.internals.input
  const step = (fn: () => void) => {
    web.run('log.length = 0')
    fn()
    return web.json<string[]>('log')
  }
  assert.deepEqual(step(() => entry.preedit('ni')), ['compositionstart|||'])
  assert.deepEqual(step(() => {
    input.key('keydown', 'Enter', 'Enter')
    input.key('keyup', 'Enter', 'Enter')
  }), ['keydown|Enter|13|true', 'keypress|Enter|13|true', 'keyup|Enter|13|true'])
  assert.deepEqual(step(() => entry.commit('你')), ['compositionend|你||'])
  assert.deepEqual(step(() => {
    input.key('keydown', 'Enter', 'Enter')
    input.key('keyup', 'Enter', 'Enter')
  }), ['keydown|Enter|13|false', 'keypress|Enter|13|false', 'keyup|Enter|13|false'])
  entry.preedit('a')
  assert.deepEqual(step(() => input.key('keyup', 'a', 'KeyA')), ['keyup|a|65|true'])
  assert.deepEqual(step(() => entry.preedit('')), ['compositionend|||'])
  assert.deepEqual(step(() => input.key('keyup', 'a', 'KeyA')), ['keyup|a|65|false'], 'a cancelled composition is over')
})
