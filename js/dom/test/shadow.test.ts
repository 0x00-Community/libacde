import assert from 'node:assert/strict'
import { test } from 'node:test'
import { page, type Web } from './harness.ts'

function marked(web: Web): string[] {
  return [...web.dom.doc.querySelectorAll('[id]')].filter((n: unknown) => web.dom.shadowChildren.has(n)).map((n: { id: string }) => n.id)
}

test('shadow root children: what the page puts in a shadow root is marked for style scoping, light children are not', async () => {
  using web = await page('<!doctype html><html><body><x-host id="host"><span id="light"></span></x-host></body></html>')
  web.run(`
    globalThis.host = document.getElementById('host')
    globalThis.root = host.attachShadow({ mode: 'open' })
    const style = document.createElement('style'); style.id = 'style'
    root.appendChild(style)
    const fragment = document.createDocumentFragment()
    for (const id of ['a', 'b']) { const el = document.createElement('i'); el.id = id; fragment.appendChild(el) }
    root.insertBefore(fragment, style)
  `)
  assert.deepEqual(marked(web).sort(), ['a', 'b', 'style'])

  web.run(`document.body.appendChild(document.getElementById('a')); host.appendChild(document.createElement('u')).id = 'light2'`)
  assert.deepEqual(marked(web).sort(), ['b', 'style'])

  web.run(`root.innerHTML = '<style id="s2"></style><div id="d2"><p id="deep"></p></div>'`)
  assert.deepEqual(marked(web).sort(), ['d2', 's2'])

  web.run(`const fresh = document.createElement('em'); fresh.id = 'r'; root.replaceChildren(fresh)`)
  assert.deepEqual(marked(web), ['r'])
})
