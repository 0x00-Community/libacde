import assert from 'node:assert/strict'
import { test } from 'node:test'
import { bindHost } from '../../../dom/src/core/host.ts'
import { page } from '../../../dom/test/harness.ts'
import { MockHost } from '../../../dom/test/mock/host.ts'
import { DragDrop, DragSource } from '../../src/dnd.ts'

bindHost({}, new MockHost())

const HTML = '<!doctype html><html><body><div id="dock"><b id="icon" draggable="true">app</b></div><div id="desk"></div></body></html>'

async function dragging(listen: (desk: Element) => void) {
  const web = await page(HTML)
  const document = web.context['document'] as Document
  const [icon, desk] = [document.getElementById('icon')!, document.getElementById('desk')!]
  listen(desk)
  const effects: string[] = []
  icon.addEventListener('dragstart', (e) => (e as DragEvent).dataTransfer!.setData('text/plain', 'app'))
  icon.addEventListener('dragend', (e) => effects.push((e as DragEvent).dataTransfer!.dropEffect))
  const drop = new DragDrop(web.internals)
  const source = new DragSource(web.internals, () => drop.ownDragStarted(), () => null)
  source.press(icon, 0, 0)
  source.move(icon, 20, 0, () => {})
  const id = web.internals.idOf(desk as never)
  drop.handle({ type: 'dndenter', target: id, x: 30, y: 30, mime: ['text/plain'] })
  drop.handle({ type: 'dnddrop', target: id, x: 30, y: 30, data: { 'text/plain': 'app' } })
  return { web, source, drop, effects }
}

test('a drop the target page did not take ends the drag as none, whatever the compositor says', async () => {
  const { web, source, drop, effects } = await dragging(() => {})
  using _ = web
  source.end(true, drop.landed())
  assert.deepEqual(effects, ['none'])
})

test('a target that cancels dragover and handles drop sets the dropEffect the source sees', async () => {
  const { web, source, drop, effects } = await dragging((desk) => {
    desk.addEventListener('dragover', (e) => {
      e.preventDefault()
      ;(e as DragEvent).dataTransfer!.dropEffect = 'move'
    })
    desk.addEventListener('drop', (e) => e.preventDefault())
  })
  using _ = web
  source.end(true, drop.landed())
  assert.deepEqual(effects, ['move'])
})

test('a target that takes dragover but leaves drop unhandled is none; no drop at all is none', async () => {
  const { web, source, drop, effects } = await dragging((desk) => desk.addEventListener('dragover', (e) => e.preventDefault()))
  using _ = web
  source.end(true, drop.landed())
  assert.deepEqual(effects, ['none'])
  assert.equal(drop.landed(), null, 'the outcome is taken once')
})

test('a drop elsewhere follows the compositor; a new drag of this page forgets an earlier drop on it', async () => {
  const { web, source, drop, effects } = await dragging(() => {})
  using _ = web
  drop.ownDragStarted()
  source.end(true, drop.landed())
  source.end(false, null)
  assert.deepEqual(effects, ['copy'])
})

test('a drag that carries only files starts on the host with them; bytes stay bytes, handle files go by their key', async () => {
  const web = await page(HTML)
  using _ = web
  const document = web.context['document'] as Document
  const icon = document.getElementById('icon')!
  const handle = web.internals.handles.of({ name: 'lent.txt', path: 'lent-file:file-2' }, 'file', 'read')
  const folder = web.internals.handles.of({ name: 'trip', path: 'lent:work/trip' }, 'directory', 'read')
  const File = web.context['File'] as typeof globalThis.File
  icon.addEventListener('dragstart', (e) => {
    const transfer = (e as DragEvent).dataTransfer!
    transfer.items.add(new File([new Uint8Array([1, 2, 3])], 'made.bin'))
    web.internals.handles.transfer(transfer, null, folder)
    web.internals.handles.transfer(transfer, new File(['x'], 'lent.txt'), handle)
  })
  const started: unknown[] = []
  const source = new DragSource(web.internals, (data, _icon, files) => started.push({ data, files }), () => null)
  source.press(icon, 0, 0)
  source.move(icon, 20, 0, () => {})
  assert.equal(started.length, 1)
  const [{ data, files }] = started as [{ data: Record<string, string>; files: { key?: string; name?: string; data?: Uint8Array }[] }]
  assert.deepEqual(Object.keys(data), [])
  assert.deepEqual(Array.from(files, (f) => f.key ?? `${f.name}:${[...f.data!].join(',')}`), ['made.bin:1,2,3', 'lent-file:file-2', 'lent:work/trip'])
})

test('a drag with neither data nor files stays inside the page', async () => {
  const web = await page(HTML)
  using _ = web
  const icon = (web.context['document'] as Document).getElementById('icon')!
  const started: unknown[] = []
  const source = new DragSource(web.internals, (...args) => started.push(args), () => null)
  source.press(icon, 0, 0)
  assert.equal(source.move(icon, 20, 0, () => {}), true)
  assert.deepEqual(started, [])
})
