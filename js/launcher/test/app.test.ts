import assert from 'node:assert/strict'
import { describe, test } from 'node:test'
import { askDialog, route, wallpaperOf } from '../src/app/calls.ts'
import { PageCalls } from '../src/app/page.ts'

const alone = { window: 1, desktop: false, managed: false }

describe('the single-app launcher answers its window and page calls', () => {
  test('without a manager the title, the menus and the file pickers stay here; with one they go to it', () => {
    assert.equal(route('window', 'setTitle', ['x'], alone), 'title')
    assert.equal(route('window', 'setMenus', [[]], alone), 'menus')
    assert.equal(route('page', 'open', [{}], alone), 'page')
    assert.equal(route('page', 'save', [{}], alone), 'page')
    assert.equal(route('page', 'notify', [{}], alone), 'page')
    assert.equal(route('page', 'shown', [], alone), 'acknowledge')
    assert.equal(route('page', 'download', [], alone), 'unsupported')
    assert.equal(route('window', 'setTitle', ['x'], { ...alone, managed: true }), 'manager')
    assert.equal(route('page', 'devreload', [], alone), 'devreload')
    assert.equal(route('page', 'devreload', [], { ...alone, managed: true }), 'devreload')
    assert.equal(route('window', 'setFrame', [{}], alone), 'frame', 'the launcher keeps the frame a page chose for its next document')
    assert.equal(route('window', 'setFrame', [{}], { ...alone, managed: true }), 'frame')
  })

  test('a page dialog is routed here, managed or not, and answers its token with what the manager said', async () => {
    assert.equal(route('window', 'dialog', [{}], alone), 'dialog')
    assert.equal(route('window', 'dialog', [{}], { ...alone, managed: true }), 'dialog')
    const answered: [number, string][] = []
    const answer = (token: number, json: string) => void answered.push([token, json])
    const asked: unknown[][] = []
    const manager = (reply: Promise<unknown>) => ({
      call: (...args: unknown[]) => {
        asked.push(args)
        return reply
      },
    })
    await askDialog({ kind: 'prompt', message: 'Name?', value: 'x', token: 4 }, manager(Promise.resolve({ accept: true, text: 'Ada' })), answer)
    assert.deepEqual(asked, [['window', 'dialog', [{ kind: 'prompt', message: 'Name?', value: 'x' }]]], 'the token stays here')
    await askDialog({ kind: 'confirm', message: 'Go?', token: 5 }, manager(Promise.reject(new Error('no desktop'))), answer)
    await askDialog({ kind: 'alert', message: 'Hi', token: 6 }, null, answer)
    await askDialog({ kind: 'confirm', message: 'Go?', token: 7 }, manager(Promise.resolve({ accept: 'yes' })), answer)
    assert.deepEqual(answered, [[4, '{"accept":true,"text":"Ada"}'], [5, 'null'], [6, 'null'], [7, 'null']])
    await assert.rejects(askDialog({ kind: 'alert', message: 'Hi' }, null, answer), /no token/)
  })

  test('the file pickers hand the host the window title and sanitized filters, and pass back the lent files', async () => {
    const seen: unknown[] = []
    const book = { name: 'file', label: 'a.epub', writable: false }
    const out = { name: 'file-2', label: 'out.md', writable: true }
    const pages = new PageCalls({
      label: 'Reader',
      title: () => 'a.epub',
      language: () => 'en',
      openFiles: async (title, multiple, filters) => {
        seen.push({ title, multiple, filters })
        return [book]
      },
      saveFile: async (title, name, filters) => {
        seen.push({ title, name, filters })
        return out
      },
      folder: async (title, writable) => {
        seen.push({ title, writable })
        return { name: 'work', label: 'Notes' }
      },
      choose: async (kind, title, multiple, filters, name) => {
        seen.push({ kind, title, multiple, filters, name })
        return { paths: ['/Users/me/a.epub'] }
      },
      unlend: async () => undefined,
      dropped: async () => null,
    })
    assert.deepEqual(await pages.call('open', [{ multiple: true, filters: [{ name: 'Books', globs: ['*.epub'] }] }]), [book])
    assert.deepEqual(await pages.call('save', [{ name: 'notes.md' }]), out)
    assert.deepEqual(await pages.call('folder', [{ title: 'Reader: Pick', writable: true }]), { name: 'work', label: 'Notes' })
    assert.deepEqual(await pages.call('choose', [{ kind: 'save', name: 'x.md' }]), { paths: ['/Users/me/a.epub'] })
    assert.deepEqual(await pages.call('choose', [{ kind: 'folder', title: 'Pick a project', multiple: true }]), { paths: ['/Users/me/a.epub'] })
    await assert.rejects(pages.call('choose', [{ kind: 'drive' }]), /kind is open, save or folder/)
    assert.deepEqual(seen, [
      { title: 'a.epub: Open', multiple: true, filters: [{ name: 'Books', globs: ['*.epub'], mimes: [] }] },
      { title: 'a.epub: Save', name: 'notes.md', filters: [] },
      { title: 'Reader: Pick', writable: true },
      { kind: 'save', title: 'a.epub: Save', multiple: false, filters: [], name: 'x.md' },
      { kind: 'folder', title: 'Pick a project', multiple: true, filters: [], name: '' },
    ])
  })
})

test('a wallpaper is a #rrggbb or #rrggbbaa colour and an optional absolute image', () => {
  assert.deepEqual(wallpaperOf({ color: '#0E0F14' }), { color: '#0E0F14' })
  assert.deepEqual(wallpaperOf({ color: '#ffffff80', image: null }), { color: '#ffffff80', image: null })
  assert.deepEqual(wallpaperOf({ color: '#FFFFFF', image: '/usr/share/wall.png' }), { color: '#FFFFFF', image: '/usr/share/wall.png' })
  assert.throws(() => wallpaperOf({ color: 'white' }), (e: { code?: string }) => e.code === 'bad_color')
  assert.throws(() => wallpaperOf({ color: '#fff' }), (e: { code?: string }) => e.code === 'bad_color')
  assert.throws(() => wallpaperOf({ color: '#FFFFFF', image: 'wall.png' }), (e: { code?: string }) => e.code === 'bad_request')
})

test('a window keeps the schemes its pages serve; it loads documents of them and of the app\'s origin only', async () => {
  const { ServedSchemes } = await import('../src/app/schemes.ts')
  const { SessionHistory } = await import('../../page/src/history.ts')
  const caller = { window: 3, desktop: false, managed: true }
  assert.equal(route('window', 'serveScheme', ['app', true], caller), 'serveScheme', 'kept here, also under a manager')
  let served = ServedSchemes.added([], 'app', true)!
  served = ServedSchemes.added(served, 'app', false)!
  assert.deepEqual(served, [['app', true]], 'standard once is standard')
  assert.equal(ServedSchemes.added(served, 'App', true), null)
  assert.equal(ServedSchemes.added(served, 'a b', true), null)
  assert.equal(ServedSchemes.pageUrl(served, 'app://obsidian.md/index.html'), true)
  assert.equal(ServedSchemes.pageUrl(served, 'http://acde.local/x'), true)
  assert.equal(ServedSchemes.pageUrl(served, 'vscode-file://vscode-app/x'), false)
  assert.equal(ServedSchemes.pageUrl(served, 'app:///index.html'), false, 'no host: no origin to live at')
  assert.equal(ServedSchemes.pageUrl(ServedSchemes.added([], 'plain', false)!, 'plain://x/index.html'), false, 'not standard: an opaque origin')
  assert.equal(ServedSchemes.pageUrl(served, 'https://example.com/'), false)
  for (const reserved of ['http', 'https', 'ws', 'wss', 'ftp', 'file', 'data', 'blob', 'javascript', 'about', 'acde', 'filesystem', 'mailto', 'tel', 'chrome', 'devtools', 'view-source']) {
    assert.equal(ServedSchemes.added(served, reserved, true), null, `${reserved} is the web's or the runtime's`)
    assert.equal(ServedSchemes.pageUrl([[reserved, true]], `${reserved}://127.0.0.1:5173/`), false, `${reserved} is never a page of the app's`)
  }
  const entry = { url: 'app://obsidian.md/', key: 'k', id: 'i', doc: '', classic: null, state: null }
  assert.equal(SessionHistory.kept({ entries: [entry], index: 1, type: 'push', from: null }), null, 'an index past the list')
  assert.equal(SessionHistory.kept({ entries: [{ ...entry, url: 1 }], index: 0, type: 'push', from: null }), null)
  assert.equal(SessionHistory.kept({ entries: [entry], index: 0, type: 'jump', from: null }), null)
  const long = SessionHistory.kept({ entries: Array.from({ length: 60 }, (_, i) => ({ ...entry, key: `k${i}` })), index: 59, type: 'push', from: null })!
  assert.deepEqual([long.entries.length, long.index, long.entries[0]!.key], [50, 49, 'k10'])
  const resource = { body: 'YT0x', type: 'application/x-www-form-urlencoded' }
  assert.deepEqual(SessionHistory.kept({ entries: [{ ...entry, resource }], index: 0, type: 'push', from: null })!.entries[0]!.resource, resource, "a form POST's body rides along")
  assert.equal(SessionHistory.kept({ entries: [entry], index: 0, type: 'push', from: null })!.entries[0]!.resource, null)
  assert.equal(SessionHistory.kept({ entries: [{ ...entry, resource: { body: 1, type: 'x' } }], index: 0, type: 'push', from: null }), null)
  assert.equal(SessionHistory.kept({ entries: [{ ...entry, resource: 'a=1' }], index: 0, type: 'push', from: null }), null)
})
