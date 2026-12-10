import assert from 'node:assert/strict'
import { test } from 'node:test'
import { page } from '../../../dom/test/harness.ts'
import { Host } from '../../src/host.ts'
import type { RawShellEvent } from '../../src/native.ts'
import { WindowList } from '../../src/remote.ts'
import { Rpc } from '../../src/rpc.ts'
import { bindNatives } from '../../src/sys/natives.ts'

bindNatives({ host: { logEnabled: () => false, log: () => {}, clock: () => performance.now() }, sys: { platform: 'linux', argv: [], pid: 1 } } as never)

class PointerSurface {
  readonly window = 1
  readonly contentOffset = [0, 0] as const
  #queue: RawShellEvent[] = []
  #wake: (() => void) | null = null
  #closed = false

  send(...events: RawShellEvent[]): void {
    this.#queue.push(...events)
    this.#wake?.()
  }

  close(): void {
    this.#closed = true
    this.send({ type: 'close' })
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

  startDrag(): void {}
  setTitle(): void {}
  requestFrame(): void {}
}

test('a draggable element starts a drag only when the page leaves pointerdown and mousedown alone, as in Chrome', async () => {
  using web = await page(`<!doctype html><html><body><div id="d" draggable="true">drag</div></body></html>`)
  web.dom.boxes.set(web.internals.idOf(web.run('document.getElementById("d")')), { x: 0, y: 0, width: 100, height: 40 })
  web.run(`globalThis.log = []; globalThis.cancel = ''
    document.addEventListener('dragstart', () => log.push('dragstart'))
    for (const type of ['pointerdown', 'mousedown']) document.addEventListener(type, (e) => { if (cancel === type) e.preventDefault() })`)
  const surface = new PointerSurface()
  const host = new Host(web.internals, web.dom as never, 1, new WindowList(new Rpc(() => {})), null)
  const running = host.run(surface as never)
  const drag = async (cancel: string) => {
    web.run(`log.length = 0; cancel = '${cancel}'`)
    surface.send({ type: 'pointermove', x: 20, y: 20 }, { type: 'pointerdown', x: 20, y: 20, button: 0 })
    for (let y = 26; y <= 80; y += 6) surface.send({ type: 'pointermove', x: 20, y })
    surface.send({ type: 'pointerup', x: 20, y: 80, button: 0 })
    await web.wait(5)
    return web.json<string[]>('log')
  }
  assert.deepEqual(await drag(''), ['dragstart'])
  assert.deepEqual(await drag('pointerdown'), [])
  assert.deepEqual(await drag('mousedown'), [])
  surface.close()
  await running
})
