import assert from 'node:assert/strict'
import { test } from 'node:test'
import { page } from '../../dom/test/harness.ts'
import type { OutgoingFile } from '@acde/dom'
import type { ClipboardBytes, Shell } from '../src/native.ts'
import type { Dropped, HandOver } from '../src/pagecalls.ts'
import { TextEntry } from '../src/text.ts'
import { Host } from '../src/host.ts'

const PNG = new Uint8Array([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])

class HostClipboard implements Shell {
  entries: ClipboardBytes[] = []
  files: readonly OutgoingFile[] = []

  setClipboard(entries: readonly ClipboardBytes[], files: readonly OutgoingFile[] = []): void {
    this.entries = entries.map((entry) => ({ type: entry.type, data: entry.data.slice() }))
    this.files = files
  }

  async clipboardTypes(): Promise<string[]> {
    return this.entries.map((entry) => entry.type)
  }

  async readClipboard(type: string): Promise<Uint8Array | null> {
    return this.entries.find((entry) => entry.type === type)?.data ?? null
  }
}

async function attached() {
  const web = await page('<!doctype html><html><body><div id="editor" tabindex="0"></div></body></html>')
  const host = new HostClipboard()
  const entry = new TextEntry(web.internals, web.dom as never)
  entry.attach(host)
  return { web, host, entry }
}

test('navigator.clipboard.write puts every type of a ClipboardItem on the host; read gives them back', async () => {
  const { web, host } = await attached()
  using _ = web
  web.context['__png'] = PNG
  await web.run(`navigator.clipboard.write([new ClipboardItem({
    'text/plain': 'hello',
    'image/png': new Blob([globalThis.__png], { type: 'image/png' }),
  })])`)
  assert.deepEqual(Array.from(host.entries, (e) => e.type), ['text/plain', 'image/png'])
  assert.equal(new TextDecoder().decode(host.entries[0]!.data), 'hello')
  assert.deepEqual([...host.entries[1]!.data], [...PNG])
  const read = await web.run<Promise<{ types: string[]; text: string; png: number[] }>>(`(async () => {
    const [item] = await navigator.clipboard.read()
    const png = new Uint8Array(await (await item.getType('image/png')).arrayBuffer())
    return { types: [...item.types], text: await (await item.getType('text/plain')).text(), png: [...png] }
  })()`)
  assert.deepEqual(JSON.parse(JSON.stringify(read)), { types: ['text/plain', 'image/png'], text: 'hello', png: [...PNG] })
  assert.equal(await web.run('navigator.clipboard.readText()'), 'hello')
  assert.deepEqual(web.json(`[ClipboardItem.supports('image/png'), ClipboardItem.supports('text/html')]`), [true, false])
  await assert.rejects(web.run(`navigator.clipboard.write([new ClipboardItem({ 'text/html': '<b>x</b>' })])`), /not supported on write/)
})

class RefusingClipboard implements Shell {
  static refused(): Error {
    return Object.assign(new Error('readClipboard: the page has no user activation'), { code: 'NotAllowedError' })
  }

  setClipboard(): void {
    throw RefusingClipboard.refused()
  }

  async clipboardTypes(): Promise<string[]> {
    throw RefusingClipboard.refused()
  }

  async readClipboard(): Promise<Uint8Array | null> {
    throw RefusingClipboard.refused()
  }
}

test('a clipboard the runtime refuses rejects the web API with NotAllowedError and keeps key presses quiet', async () => {
  const web = await page('<!doctype html><html><body><div id="editor" tabindex="0"></div></body></html>')
  using _ = web
  const entry = new TextEntry(web.internals, web.dom as never)
  entry.attach(new RefusingClipboard())
  for (const call of ['navigator.clipboard.readText()', "navigator.clipboard.writeText('x')", 'navigator.clipboard.read()']) {
    const name = await web.run<Promise<string>>(`${call}.then(() => 'resolved', (error) => error instanceof DOMException ? error.name : String(error))`)
    assert.equal(name, 'NotAllowedError', call)
  }
  web.run(`globalThis.__pasted = null
    const editor = document.getElementById('editor')
    editor.addEventListener('paste', (e) => { globalThis.__pasted = e.clipboardData.getData('text/plain') })
    editor.addEventListener('copy', (e) => { e.clipboardData.setData('text/plain', 'x'); e.preventDefault() })`)
  await entry.clipboard(web.run('document.getElementById("editor")'), 'v')
  await entry.clipboard(web.run('document.getElementById("editor")'), 'c')
  assert.equal(web.json('globalThis.__pasted'), '', 'the paste event still fires, with nothing in it')
})

test('paste hands the image to the page as a file item next to the text', async () => {
  const { web, host, entry } = await attached()
  using _ = web
  host.setClipboard([{ type: 'text/plain', data: new TextEncoder().encode('caption') }, { type: 'image/png', data: PNG }])
  web.run(`globalThis.__pasted = null
    document.getElementById('editor').addEventListener('paste', (e) => {
      const items = [...e.clipboardData.items].map((i) => [i.kind, i.type])
      globalThis.__pasted = { items, files: [...e.clipboardData.files].map((f) => [f.name, f.type, f.size]), text: e.clipboardData.getData('text/plain') }
      e.preventDefault()
    })`)
  await entry.clipboard(web.run('document.getElementById("editor")'), 'v')
  assert.deepEqual(web.json('globalThis.__pasted'), {
    items: [['string', 'text/plain'], ['file', 'image/png']],
    files: [['image.png', 'image/png', PNG.length]],
    text: 'caption',
  })
})

test('a page that copies files puts them on the host next to its text', async () => {
  const { web, host, entry } = await attached()
  using _ = web
  web.run(`document.getElementById('editor').addEventListener('copy', (e) => {
    e.clipboardData.setData('text/plain', 'notes.md')
    e.clipboardData.items.add(new File(['# hi'], 'notes.md', { type: 'text/markdown' }))
    e.preventDefault()
  })`)
  await entry.clipboard(web.run('document.getElementById("editor")'), 'c')
  assert.deepEqual(Array.from(host.entries, (e) => e.type), ['text/plain'])
  assert.deepEqual(Array.from(host.files, (f) => ('name' in f ? `${f.name}:${new TextDecoder().decode(f.data)}` : f.key)), ['notes.md:# hi'])
})

test('copy with no handler writes no files; a paste gets the files the host lent for it', async () => {
  const { web, host, entry } = await attached()
  using _ = web
  const File = web.context['File'] as typeof globalThis.File
  const handle = web.internals.handles.of({ name: 'report.pdf', path: 'lent-file:file' }, 'file', 'read')
  const folder = web.internals.handles.of({ name: 'photos', path: 'lent:work' }, 'directory', 'read')
  let asked = 0
  entry.handOver = {
    pasted: async (): Promise<readonly Dropped[]> => {
      asked++
      return [{ handle, file: new File(['%PDF'], 'report.pdf', { type: 'application/pdf' }) }, { handle: folder, file: null }]
    },
  } as unknown as HandOver
  host.setClipboard([{ type: 'text/plain', data: new TextEncoder().encode('report.pdf') }])
  web.run(`globalThis.__pasted = null
    document.getElementById('editor').addEventListener('paste', async (e) => {
      e.preventDefault()
      const items = [...e.clipboardData.items]
      const handles = await Promise.all(items.map((i) => i.getAsFileSystemHandle()))
      globalThis.__pasted = {
        types: [...e.clipboardData.types],
        files: [...e.clipboardData.files].map((f) => [f.name, f.type, f.size]),
        handles: handles.map((h) => h && [h.kind, h.name]),
      }
    })`)
  await entry.clipboard(web.run('document.getElementById("editor")'), 'v')
  await new Promise((resolve) => setTimeout(resolve, 0))
  assert.equal(asked, 1)
  assert.deepEqual(web.json('globalThis.__pasted'), {
    types: ['text/plain', 'Files'],
    files: [['report.pdf', 'application/pdf', 4]],
    handles: [null, ['file', 'report.pdf'], ['directory', 'photos']],
  })
  await entry.clipboard(web.run('document.getElementById("editor")'), 'c')
  assert.equal(host.files.length, 0)
})

test('the glue pastes on the keys the runtime opens a paste for', () => {
  const held = (given: Partial<Record<'shift' | 'ctrl' | 'alt' | 'meta', boolean>>) => ({ shift: false, ctrl: false, alt: false, meta: false, ...given })
  assert.equal(Host.pastes('v', held({ meta: true }), true), true)
  assert.equal(Host.pastes('V', held({ meta: true, shift: true }), true), true)
  assert.equal(Host.pastes('v', held({ ctrl: true }), true), false, 'Ctrl+V is no paste on macOS')
  assert.equal(Host.pastes('v', held({ ctrl: true }), false), true)
  assert.equal(Host.pastes('v', held({ meta: true }), false), false, 'Super+V is no paste elsewhere')
  assert.equal(Host.pastes('Insert', held({ shift: true }), false), true)
  assert.equal(Host.pastes('Insert', held({ shift: true }), true), false)
  assert.equal(Host.pastes('v', held({}), false), false)
})
