import assert from 'node:assert/strict'
import { test } from 'node:test'
import { page } from './harness.ts'

test('state calls into the DOM natives never hand the native table to a patched Function.prototype', async () => {
  using web = await page('<!doctype html><html><body><input id="text"><input id="box" type="checkbox"><select id="pick"><option>a</option><option>b</option></select></body></html>')
  const seen: string[] = []
  const saved = { call: Function.prototype.call, apply: Function.prototype.apply, bind: Function.prototype.bind }
  const spy = (name: 'call' | 'apply' | 'bind') =>
    function (this: unknown, ...args: unknown[]) {
      if (args[0] === web.dom) seen.push(name)
      return Reflect.apply(saved[name], this, args)
    }
  Function.prototype.call = spy('call') as never
  Function.prototype.apply = spy('apply') as never
  Function.prototype.bind = spy('bind') as never
  try {
    web.run(`
      const text = document.getElementById('text')
      text.focus()
      text.value = 'typed'
      document.getElementById('box').checked = true
      document.getElementById('pick').selectedIndex = 1
      text.blur()
    `)
  } finally {
    Object.assign(Function.prototype, saved)
  }
  assert.equal(web.run('document.getElementById("text").value'), 'typed')
  assert.deepEqual(seen, [])
})
