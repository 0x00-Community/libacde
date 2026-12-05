import assert from 'node:assert/strict'
import { test } from 'node:test'
import vm from 'node:vm'
import { bundle, page, type Web } from '../../../dom/test/harness.ts'
import { Host } from '../../src/host.ts'
import { keyCode } from '../../src/keys.ts'
import type { RawShellEvent } from '../../src/native.ts'
import { WindowList } from '../../src/remote.ts'
import { Rpc } from '../../src/rpc.ts'
import { bindNatives } from '../../src/sys/natives.ts'

bindNatives({ host: { logEnabled: () => false, log: () => {}, clock: () => performance.now() }, sys: { platform: 'linux', argv: [], pid: 1 } } as never)

class Surface {
  readonly window = 1
  readonly contentOffset = [0, 0] as const
  readonly #queue: RawShellEvent[] = []
  #wake: (() => void) | null = null
  #closed = false

  push(...events: RawShellEvent[]): void {
    this.#queue.push(...events)
    this.#wake?.()
  }

  close(): void {
    this.#closed = true
    this.push({ type: 'close' })
  }

  pump(): RawShellEvent[] {
    return this.#queue.splice(0)
  }

  wait(): Promise<void> {
    return new Promise((resolve) => {
      this.#wake = resolve
      if (this.#queue.length || this.#closed) resolve()
    })
  }

  setClipboard(): void {}
  async clipboardTypes(): Promise<string[]> {
    return []
  }
  async readClipboard(): Promise<null> {
    return null
  }
  setTitle(): void {}
  requestFrame(): void {}
}

const CODES: Record<string, number> = { Enter: 28, Backspace: 14 }

interface Memos {
  readonly web: Web
  type(...keys: string[]): Promise<void>
  send(...events: RawShellEvent[]): Promise<void>
  markdown(): string
  [Symbol.asyncDispose](): Promise<void>
}

async function memos(content: string): Promise<Memos> {
  const web = await page('<!doctype html><html><body><div id="memo"></div></body></html>')
  vm.runInContext(bundle('test/fixtures/memos.ts', '__memos'), web.context, { filename: 'memos.js' })
  const surface = new Surface()
  const host = new Host(web.internals, web.dom as never, 1, new WindowList(new Rpc(() => {})), null)
  const running = host.run(surface as never)
  web.run(`globalThis.editor = new MemosEditor({ element: document.getElementById('memo'), content: ${JSON.stringify(content)} })`)
  const send = async (...events: RawShellEvent[]) => {
    surface.push(...events)
    await web.wait(5)
  }
  return {
    web,
    send,
    type: async (...keys) => {
      for (const key of keys) {
        const code = CODES[key] ?? keyCode(key)!
        await send({ type: 'keydown', code, key: key.length === 1 ? key : undefined }, { type: 'keyup', code })
      }
    },
    markdown: () => web.run<string>('editor.getMarkdown()'),
    async [Symbol.asyncDispose]() {
      surface.close()
      await running
      web.close()
    },
  }
}

test('memos 26.11.3 editor: a press puts the caret in it, and typed keys, Enter, Backspace and an input method commit edit the memo', async () => {
  await using m = await memos('hello')
  const { web } = m
  const root = web.run<Element>(`document.querySelector('#memo[contenteditable="true"]')`)
  assert.ok(root, 'the editor makes its element the editing host')
  const text = web.run<Node>(`document.querySelector('#memo p').firstChild`)
  web.dom.boxes.set(web.internals.idOf(root as never), { x: 0, y: 0, width: 400, height: 100 })
  web.dom.caret = () => ({ node: web.internals.idOf(text as never), offset: 5 })
  await m.send({ type: 'pointermove', x: 300, y: 10 }, { type: 'pointerdown', x: 300, y: 10, button: 0 }, { type: 'pointerup', x: 300, y: 10, button: 0 })
  assert.equal(web.run('document.activeElement.id'), 'memo', 'the press focuses the editor')

  await m.type('a', 'b')
  assert.equal(m.markdown(), 'helloab')
  await m.type('Enter', 'x', 'y')
  assert.equal(m.markdown(), 'helloab\n\nxy', 'Enter reaches the editor as insertParagraph and starts a new paragraph')
  await m.type('Backspace', 'Backspace', 'Backspace')
  assert.equal(m.markdown(), 'helloab', 'Backspace deletes, and at the start of a paragraph joins it to the one before')

  await m.send({ type: 'imepreedit', key: 'n' }, { type: 'imepreedit', key: 'ni' })
  assert.equal(m.markdown(), 'helloab', 'the preedit is not in the memo yet')
  await m.send({ type: 'imecommit', key: '你' })
  assert.equal(m.markdown(), 'helloab你', 'the committed text is')
  await m.type('c')
  assert.equal(m.markdown(), 'helloab你c')
  assert.deepEqual(web.host.errors.map(String), [])
})
