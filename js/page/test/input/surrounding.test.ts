import assert from 'node:assert/strict'
import { test } from 'node:test'
import { bindHost } from '../../../dom/src/core/host.ts'
import { page } from '../../../dom/test/harness.ts'
import { MockHost } from '../../../dom/test/mock/host.ts'
import { InputMethod } from '../../src/ime.ts'
import { surrounding, TextEntry, textPoint } from '../../src/text.ts'

bindHost({}, new MockHost())

const EDITOR = `<!doctype html><html><body><div id="ed" class="cm-content" contenteditable="true">`
  + `<div class="cm-line">abc</div><div class="cm-line">xy</div><div class="cm-line"><br></div><div class="cm-line">你好</div>`
  + `</div></body></html>`

const TEXT = 'abc\nxy\n\n你好'

function lines(web: { run(code: string): unknown }): Element[] {
  return [...(web.run(`document.getElementById('ed').children`) as HTMLCollection)]
}

test('the surrounding text is the whole editor as plain text, one line per line element', async () => {
  using web = await page(EDITOR)
  const editor = web.run(`document.getElementById('ed')`) as Element
  const [first, second, empty, last] = lines(web)
  const around = (node: Node, offset: number) => surrounding(editor, { node, offset }, { node, offset })
  assert.deepEqual(around(second!.firstChild!, 1), { text: TEXT, cursor: 5, anchor: 5 }, 'in a text node')
  assert.deepEqual(around(last!, 1), { text: TEXT, cursor: 10, anchor: 10 }, 'on the line element, after its text')
  assert.deepEqual(around(empty!, 0), { text: TEXT, cursor: 7, anchor: 7 }, 'on an empty line')
  assert.deepEqual(around(first!, 0), { text: TEXT, cursor: 0, anchor: 0 }, 'before the first line')
  const selected = surrounding(editor, { node: last!, offset: 1 }, { node: first!.firstChild!, offset: 1 })
  assert.deepEqual(selected, { text: TEXT, cursor: 10, anchor: 1 }, 'a selection keeps its anchor')
})

test('the surrounding text is cut to the limit around the cursor and the offsets follow the cut', async () => {
  using web = await page(EDITOR)
  const editor = web.run(`document.getElementById('ed')`) as Element
  const [first, , , last] = lines(web)
  const cut = surrounding(editor, { node: last!, offset: 1 }, { node: first!.firstChild!, offset: 0 }, 3)
  assert.deepEqual(cut, { text: '\n你好', cursor: 3, anchor: 0 })
})

test('a point on a line element becomes the text node beside it', async () => {
  using web = await page(EDITOR)
  const [first, , empty, last] = lines(web)
  assert.deepEqual(textPoint({ node: last!, offset: 1 }), { node: last!.firstChild, offset: 2 })
  assert.deepEqual(textPoint({ node: first!, offset: 0 }), { node: first!.firstChild, offset: 0 })
  assert.equal(textPoint({ node: empty!, offset: 0 }), null, 'an empty line has no text node')
})

test('an editor caret on a line element reaches the input method with the whole editor and the right cursor', async () => {
  using web = await page(EDITOR)
  const calls: unknown[][] = []
  const ime = InputMethod.of({ textInput: true, setTextInput: (...args: unknown[]) => void calls.push(args) })!
  const entry = new TextEntry(web.internals, web.dom as never)
  entry.attachIme(ime)
  web.run(`document.getElementById('ed').focus()`)
  const at = (line: number, offset: number) => {
    web.run(`getSelection().collapse(document.getElementById('ed').children[${line}], ${offset})`)
    entry.report()
    return (calls.at(-1) as unknown[]).slice(0, 3)
  }
  assert.deepEqual(at(3, 1), [TEXT, 10, 10], 'after 你好 the cursor is after both characters')
  assert.deepEqual(at(2, 0), [TEXT, 7, 7], 'on the empty line')
})

test('deleting around an editor caret removes the text through the editor\'s input events', async () => {
  using web = await page(EDITOR)
  const ime = InputMethod.of({ textInput: true, setTextInput: () => undefined })!
  const entry = new TextEntry(web.internals, web.dom as never)
  entry.attachIme(ime)
  web.run(`const ed = document.getElementById('ed'); ed.focus(); globalThis.seen = []
    ed.addEventListener('beforeinput', (e) => seen.push(e.inputType)); ed.addEventListener('input', (e) => seen.push('input'))`)
  const line = (n: number) => web.run(`document.getElementById('ed').children[${n}].textContent`)
  web.run(`getSelection().collapse(document.getElementById('ed').children[3], 1)`)
  entry.report()
  entry.deleteSurrounding(6, 0)
  assert.equal(line(3), '', 'the caret on the line element: 你好 (6 bytes) before it is gone')
  assert.equal(web.run(`seen.join()`), 'deleteContentBackward,input')
  web.run(`getSelection().collapse(document.getElementById('ed').children[1].firstChild, 2)`)
  entry.report()
  entry.deleteSurrounding(1, 0)
  assert.equal(line(1), 'x', 'the caret in a text node')
  assert.equal(line(0), 'abc', 'nothing else changes')
})

test('a preedit right after deleting around an editor caret is placed on the caret\'s line, not the editor\'s top', async () => {
  using web = await page(EDITOR)
  const editor = web.run(`document.getElementById('ed')`) as Element
  const fourth = editor.children[3]!
  const lineId = web.internals.idOf(fourth as never)
  const dom = { caretRect: () => [0, 0, 0, 0], rect: (id: number) => (id === lineId ? [40, 80, 300, 20] : [40, 10, 300, 400]) }
  const entry = new TextEntry(web.internals, dom as never)
  entry.attachIme(InputMethod.of({ textInput: true, setTextInput: () => undefined })!)
  web.run(`document.getElementById('ed').focus(); getSelection().collapse(document.getElementById('ed').children[3], 1)`)
  entry.report()
  entry.deleteSurrounding(6, 0)
  entry.preedit('you d')
  const style = String(web.run(`[...document.body.children].find((e) => e.textContent === 'you d')?.getAttribute('style')`))
  assert.match(style, /left:40px;top:80px;/, `the preedit sits on line 4, where the emptied text node is: ${style}`)
})
