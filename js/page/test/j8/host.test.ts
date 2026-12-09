import assert from 'node:assert/strict'
import { test } from 'node:test'
import { hostOf, type J8Host, unregistered } from '../../src/j8/host.ts'

test('the page host hands the runtime its app scheme natives', () => {
  const added: [string, boolean][] = []
  const natives = {
    addAppScheme: (name: string, standard: boolean) => void added.push([name, standard]),
    appSchemes: () => added,
  } as unknown as J8Host
  const host = hostOf(natives, {} as never, unregistered)
  assert.equal(typeof host.addAppScheme, 'function')
  host.addAppScheme!('myapp', true)
  assert.deepEqual(host.appSchemes!(), [['myapp', true]])
})
