import assert from 'node:assert/strict'
import { test } from 'node:test'
import { page } from './harness.ts'

test('an element has no own or inherited key that reveals its native id', async () => {
  using web = await page('<!doctype html><html><body><img id=i><svg id=s></svg><canvas id=c></canvas></body></html>')
  const keys = web.json<string[]>(`(() => {
    const seen = []
    for (const id of ['i', 's', 'c']) {
      for (let at = document.getElementById(id); at !== null; at = Object.getPrototypeOf(at)) {
        for (const key of Reflect.ownKeys(at)) if (typeof key === 'symbol' && key.description === 'id') seen.push(id + ' ' + String(key))
      }
    }
    for (const key of Reflect.ownKeys(document)) if (typeof key === 'symbol' && key.description === 'id') seen.push('document ' + String(key))
    return seen
  })()`)
  assert.deepEqual(keys, [])
})

test('an object that only looks like an <img> is no image source', async () => {
  using web = await page('<!doctype html><html><body><img id=i><canvas id=c width=8 height=8></canvas></body></html>')
  const made = web.json<string[]>(`(() => {
    const ctx = document.getElementById('c').getContext('2d')
    const tried = (source) => { try { return ctx.createPattern(source, 'repeat') ? 'pattern' : 'null' } catch (error) { return error.name } }
    return [tried(document.getElementById('i')), tried({ localName: 'img', naturalWidth: 8, naturalHeight: 8 }), tried(Object.create(HTMLImageElement.prototype))]
  })()`)
  assert.deepEqual(made, ['pattern', 'TypeError', 'TypeError'])
})
