import assert from 'node:assert/strict'
import { describe, test } from 'node:test'
import { StorageHold } from '../../src/app/storage.ts'

const place = (key: string, dir: string | null = `/data/${key}`) => ({ key, dir, legacy: null })

function natives() {
  const calls: string[] = []
  let next = 0
  const given = {
    holdStorage: (p: { key: string }) => {
      next += 1
      calls.push(`hold ${p.key} #${next}`)
      return next
    },
    releaseStorage: (id: number) => {
      calls.push(`release #${id}`)
      return true
    },
  }
  return { given, calls }
}

describe('a window holds its storage partition between page loads', () => {
  test('one hold for the window however often the page is spawned again; released once at the end', () => {
    const { given, calls } = natives()
    const storage = new StorageHold(() => given)
    storage.hold(place('app-notes'))
    storage.hold(place('app-notes'))
    storage.hold({ ...place('app-notes') })
    assert.deepEqual(calls, ['hold app-notes #1'])
    storage.release()
    storage.release()
    assert.deepEqual(calls, ['hold app-notes #1', 'release #1'])
  })

  test('a new place (a dev reload with fresh grants) is held before the old one goes, so a shared partition never drops to no lease', () => {
    const { given, calls } = natives()
    const storage = new StorageHold(() => given)
    storage.hold(place('app-notes'))
    storage.hold(place('app-notes', '/other/app-notes'))
    assert.deepEqual(calls, ['hold app-notes #1', 'hold app-notes #2', 'release #1'])
    storage.hold(null)
    assert.deepEqual(calls.at(-1), 'release #2')
    storage.release()
    assert.equal(calls.length, 4)
  })

  test('no storage grant or no native: nothing held, nothing to release', () => {
    const { given, calls } = natives()
    const storage = new StorageHold(() => given)
    storage.hold(undefined)
    storage.release()
    assert.deepEqual(calls, [])
    const bare = new StorageHold(() => ({}))
    bare.hold(place('app-notes'))
    assert.doesNotThrow(() => bare.release())
  })
})
