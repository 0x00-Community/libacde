import assert from 'node:assert/strict'
import { test } from 'node:test'
import type { AppMenuItem, AppMenuSelectEvent } from '@acde/api'
import { page, type Web } from '../../dom/test/harness.ts'
import { Host } from '../src/host.ts'
import { keyCode } from '../src/keys.ts'
import type { ClipboardBytes, RawShellEvent } from '../src/native.ts'
import { WindowList, WindowSelf } from '../src/remote.ts'
import { Rpc } from '../src/rpc.ts'
import { bindNatives } from '../src/sys/natives.ts'

bindNatives({ host: { logEnabled: () => false, log: () => {}, clock: () => performance.now() }, sys: { platform: 'linux', argv: [], pid: 1 } } as never)

class KeySurface {
  readonly window = 1
  readonly contentOffset = [0, 0] as const
  readonly clipboard: ClipboardBytes[] = []
  #queue: RawShellEvent[] = []
  #wake: (() => void) | null = null
  #closed = false

  press(chord: string): void {
    const codes = chord.split('+').map((name) => keyCode(name)!)
    for (const code of codes) this.#queue.push({ type: 'keydown', code, key: name(code) })
    for (const code of codes.reverse()) this.#queue.push({ type: 'keyup', code })
    this.#wake?.()
  }

  close(): void {
    this.#closed = true
    this.#queue.push({ type: 'close' })
    this.#wake?.()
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

  setClipboard(entries: readonly ClipboardBytes[]): void {
    this.clipboard.splice(0, Infinity, ...entries)
  }

  async clipboardTypes(): Promise<string[]> {
    return this.clipboard.map((entry) => entry.type)
  }

  async readClipboard(type: string): Promise<Uint8Array | null> {
    return this.clipboard.find((entry) => entry.type === type)?.data ?? null
  }

  setTitle(): void {}
  requestFrame(): void {}
}

function name(code: number): string | undefined {
  for (const letter of 'abcdefghijklmnopqrstuvwxyz') if (keyCode(letter) === code) return letter
  return undefined
}

interface Rig {
  readonly web: Web
  readonly surface: KeySurface
  readonly host: Host
  readonly chosen: string[]
  menus(items: readonly (Partial<AppMenuItem> & { id: string })[]): void
  press(chord: string): Promise<void>
  [Symbol.asyncDispose](): Promise<void>
}

async function rig(mac: boolean): Promise<Rig> {
  const web = await page(`<!doctype html><html><body>
    <p id="text">some words</p><textarea id="area">abc</textarea>
    <script>
      window.__keys = []
      window.__take = new Set()
      addEventListener('keydown', (e) => {
        __keys.push(e.code)
        if (__take.has(e.code)) e.preventDefault()
      })
      for (const type of ['copy', 'paste']) document.addEventListener(type, (e) => __keys.push(type))
    </script></body></html>`)
  const surface = new KeySurface()
  const host = new Host(web.internals, web.dom as never, 1, new WindowList(new Rpc(() => {})), null)
  host.mac = mac
  const self = new WindowSelf(new Rpc(() => {}), surface as never, web.context as never, null, WindowSelf.output(800, 600, 1))
  host.onMenuKey = (keycode, modifiers) => self.menuKey(keycode, modifiers, host.mac)
  const chosen: string[] = []
  const running = host.run(surface as never)
  return {
    web,
    surface,
    host,
    chosen,
    menus: (items) => self.host.setMenus([{
      id: 'probe',
      label: 'Probe',
      items: items.map((item) => ({ label: item.id, ...item, onSelect: (event: AppMenuSelectEvent) => void chosen.push(`${item.id} shortcut=${event.shortcut}`) })),
    }]),
    press: async (chord) => {
      surface.press(chord)
      await web.wait(5)
    },
    async [Symbol.asyncDispose]() {
      surface.close()
      await running
      web.close()
    },
  }
}

const keys = (web: Web) => web.json<string[]>('__keys.splice(0)')

test('a menu shortcut goes to the page first and chooses the item only when the page leaves it unhandled', async () => {
  await using r = await rig(false)
  r.menus([{ id: 'palette', shortcut: 'mod+shift+p' }])
  r.web.run(`__take.add('KeyP')`)
  await r.press('ctrl+shift+p')
  assert.deepEqual(keys(r.web), ['ControlLeft', 'ShiftLeft', 'KeyP'], 'the page saw the whole chord')
  assert.deepEqual(r.chosen, [], 'the page cancelled the keydown, so the menu stays out of it')
  r.web.run(`__take.clear()`)
  await r.press('ctrl+shift+p')
  assert.deepEqual(keys(r.web), ['ControlLeft', 'ShiftLeft', 'KeyP'])
  assert.deepEqual(r.chosen, ['palette shortcut=true'])
})

test('mod is Meta on macOS and Ctrl elsewhere', async () => {
  {
    await using r = await rig(true)
    r.menus([{ id: 'find', shortcut: 'mod+f' }])
    await r.press('ctrl+f')
    await r.press('meta+f')
    assert.deepEqual(r.chosen, ['find shortcut=true'])
  }
  {
    await using r = await rig(false)
    r.menus([{ id: 'find', shortcut: 'mod+f' }])
    await r.press('meta+f')
    await r.press('ctrl+f')
    assert.deepEqual(r.chosen, ['find shortcut=true'])
  }
})

test('an item shows a shortcut it does not register, and a disabled item or one without onSelect is not chosen', async () => {
  await using r = await rig(false)
  r.menus([
    { id: 'shown', shortcut: 'ctrl+k', registerShortcut: false },
    { id: 'off', shortcut: 'ctrl+j', disabled: true },
  ])
  await r.press('ctrl+k')
  await r.press('ctrl+j')
  assert.deepEqual(r.chosen, [])
  assert.deepEqual(keys(r.web), ['ControlLeft', 'KeyK', 'ControlLeft', 'KeyJ'])
})

test('editing keys stay with a text field; the menu gets them where they edit nothing', async () => {
  await using r = await rig(false)
  r.menus([{ id: 'copy', shortcut: 'mod+c' }, { id: 'all', shortcut: 'mod+a' }, { id: 'n', shortcut: 'n' }])
  r.web.run(`document.getElementById('area').focus()`)
  await r.press('n')
  await r.press('ctrl+a')
  await r.press('ctrl+c')
  assert.equal(r.web.run(`document.getElementById('area').value`), 'abcn', 'n typed into the field')
  assert.deepEqual(r.chosen, [], 'select all and copy were the field\'s')
  assert.ok(keys(r.web).includes('copy'), 'the copy went to the page')
  r.web.run(`document.activeElement.blur(); getSelection().removeAllRanges()`)
  await r.press('ctrl+c')
  await r.press('ctrl+a')
  await r.press('n')
  assert.deepEqual(r.chosen, ['copy shortcut=true', 'all shortcut=true', 'n shortcut=true'])
  assert.ok(!keys(r.web).includes('copy'), 'no copy event when the menu took the key')
})

test('Alt with a letter types nothing outside macOS, so the menu gets it even in a text field', async () => {
  {
    await using r = await rig(false)
    r.menus([{ id: 'altn', shortcut: 'alt+n' }])
    r.web.run(`document.getElementById('area').focus()`)
    await r.press('alt+n')
    assert.deepEqual(r.chosen, ['altn shortcut=true'])
    assert.equal(r.web.run(`document.getElementById('area').value`), 'abc')
  }
  {
    await using r = await rig(true)
    r.menus([{ id: 'altn', shortcut: 'alt+n' }])
    r.web.run(`document.getElementById('area').focus()`)
    await r.press('alt+n')
    assert.deepEqual(r.chosen, [], 'Option types a character on macOS')
  }
})

test('a pick in a menu calls onSelect with shortcut false', async () => {
  const self = new WindowSelf(new Rpc(() => {}), {} as never, {} as never, null, WindowSelf.output(800, 600, 1))
  const seen: AppMenuSelectEvent[] = []
  self.host.setMenus([{ id: 'file', label: 'File', items: [{ id: 'new', label: 'New', shortcut: 'mod+n', onSelect: (event) => void seen.push(event) }] }])
  await self.serve('menu', ['file', 'new'])
  assert.deepEqual(seen, [{ shortcut: false }])
})

test('the key names a menu shortcut uses parse', () => {
  for (const name of ['grave', 'apostrophe', 'Page_Up', 'Page_Down', 'equal', 'minus', 'comma', 'period', 'slash', 'backslash', 'semicolon',
    'bracketleft', 'bracketright', 'space', 'Tab', 'BackSpace', 'Delete', 'Insert', 'Return', 'Escape', 'Up', 'Down', 'Left', 'Right',
    'Home', 'End', 'F1', 'F12', 'a', '0']) {
    assert.notEqual(keyCode(name), null, name)
  }
})
