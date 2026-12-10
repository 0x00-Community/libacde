import assert from 'node:assert/strict'
import { test } from 'node:test'
import { page } from './harness.ts'

type Node = Uint8Array | 'dir' | 'link'

const SYSTEM_TYPES: Record<string, string> = { '.png': 'image/png', '.txt': 'text/plain', '.md': 'text/markdown' }
const systemType = (name: string) => SYSTEM_TYPES[name.slice(name.lastIndexOf('.')).toLowerCase()] ?? ''

function chooser(answer: { open?: string[] | null; save?: string | null; directory?: string | null; private?: string }, files: Map<string, Node>) {
  const asked: unknown[] = []
  const name = (path: string) => path.split('/').pop()!
  const kind = (node: Node | undefined) =>
    node === undefined ? null : node === 'dir' ? ('directory' as const) : node === 'link' ? ('other' as const) : ('file' as const)
  const under = (dir: string) => [...files.keys()].filter((path) => path.startsWith(`${dir}/`))
  return {
    asked,
    files: {
      open: async (options: unknown) => {
        asked.push(options)
        return answer.open ? answer.open.map((path) => ({ name: name(path), path })) : null
      },
      save: async (options: unknown) => {
        asked.push(options)
        return answer.save ? { name: name(answer.save), path: answer.save } : null
      },
      read: async (file: { path: string }) => {
        const node = files.get(file.path)
        return ArrayBuffer.isView(node) ? { bytes: node as Uint8Array, lastModified: 1000 } : null
      },
      write: async (file: { path: string }, bytes: Uint8Array) => void files.set(file.path, bytes.slice()),
      directory: async (options: unknown) => {
        asked.push(options)
        return answer.directory ? { name: name(answer.directory), path: answer.directory } : null
      },
      privateDirectory: () => (answer.private ? { name: '', path: answer.private } : null),
      entries: async (dir: { path: string }) =>
        under(dir.path)
          .filter((path) => !path.slice(dir.path.length + 1).includes('/'))
          .map((path) => ({ name: name(path), path, kind: kind(files.get(path))! })),
      entry: async (dir: { path: string }, child: string, create: 'file' | 'directory' | null) => {
        const path = `${dir.path}/${child}`
        if (!files.has(path) && create) files.set(path, create === 'directory' ? 'dir' : new Uint8Array(0))
        const found = kind(files.get(path))
        return found ? { name: child, path, kind: found } : null
      },
      remove: async (dir: { path: string }, child: string, recursive: boolean) => {
        const path = `${dir.path}/${child}`
        if (!files.has(path)) return false
        if (under(path).length && !recursive) throw Object.assign(new Error('directory is not empty'), { code: 'ENOTEMPTY' })
        for (const inner of under(path)) files.delete(inner)
        files.delete(path)
        return true
      },
    },
  }
}

test('<input type=file>: activation opens the chooser; the picked files are its files (input, change, FormData)', async () => {
  using web = await page('<!doctype html><html><body><form><input id="f" type="file" name="doc" accept=".png,image/jpeg" multiple></form></body></html>')
  const files = new Map([['/home/u/a.png', new TextEncoder().encode('PNG')], ['/home/u/b.txt', new TextEncoder().encode('hello')]])
  const c = chooser({ open: ['/home/u/a.png', '/home/u/b.txt'] }, files)
  web.internals.env.files = c.files
  web.internals.env.fileType = systemType
  web.run(`globalThis.out = []; const f = document.getElementById('f')
    f.addEventListener('input', () => out.push('input'))
    f.addEventListener('change', async () => {
      out.push('change', f.files.length, f.files[0].name, f.files[0].type, f.files[1].type, f.value, await f.files[1].text())
      out.push(new FormData(f.form).getAll('doc').map((x) => x.name).join())
    })
    f.click()`)
  await web.wait(5)
  const filters = [{ name: '.png, image/jpeg', globs: ['*.png'], mimes: ['image/jpeg'] }]
  assert.deepEqual(JSON.parse(JSON.stringify(c.asked)), [{ multiple: true, directory: false, filters }])
  assert.deepEqual(web.json('out'), ['input', 'change', 2, 'a.png', 'image/png', 'text/plain', 'C:\\fakepath\\a.png', 'hello', 'a.png,b.txt'])
  web.run(`document.getElementById('f').value = ''; out = [document.getElementById('f').files.length]`)
  assert.deepEqual(web.json('out'), [0])
})

test('<input type=file>: a cancelled chooser (or none) fires cancel and keeps the files; showPicker opens it too', async () => {
  using web = await page('<!doctype html><html><body><input id="f" type="file"></body></html>')
  web.run(`globalThis.out = []; const f = document.getElementById('f')
    f.addEventListener('cancel', () => out.push('cancel')); f.addEventListener('change', () => out.push('change'))
    f.click()`)
  await web.wait(5)
  assert.deepEqual(web.json('out'), ['cancel'])
  const c = chooser({ open: null }, new Map())
  web.internals.env.files = c.files
  web.run(`out = []; document.getElementById('f').showPicker()`)
  await web.wait(5)
  assert.deepEqual(web.json('out'), ['cancel'])
  assert.equal(c.asked.length, 1)
})

test('showOpenFilePicker / showSaveFilePicker: handles over the picked files; cancelled is an AbortError', async () => {
  using web = await page()
  const files = new Map([['/home/u/notes.md', new TextEncoder().encode('# notes')]])
  const c = chooser({ open: ['/home/u/notes.md'], save: '/home/u/out.json' }, files)
  web.internals.env.files = c.files
  web.internals.env.fileType = systemType
  web.run(`globalThis.out = []; (async () => {
    const [handle] = await showOpenFilePicker({ types: [{ description: 'Markdown', accept: { 'text/markdown': ['.md'] } }] })
    const file = await handle.getFile()
    out.push(handle.kind, handle.name, file.name, file.type, await file.text())
    const saved = await showSaveFilePicker({ suggestedName: 'out.json' })
    const w = await saved.createWritable()
    await w.write('{"a":'); await w.write(new TextEncoder().encode('1}')); await w.close()
    out.push(saved.name)
  })().catch((e) => out.push('error ' + e.name))`)
  await web.wait(5)
  assert.deepEqual(web.json('out'), ['file', 'notes.md', 'notes.md', 'text/markdown', '# notes', 'out.json'])
  assert.equal(new TextDecoder().decode(files.get('/home/u/out.json')), '{"a":1}')
  const filters = [{ name: 'Markdown', globs: ['*.md'], mimes: ['text/markdown'] }]
  assert.deepEqual(JSON.parse(JSON.stringify(c.asked)), [{ multiple: false, directory: false, filters }, { name: 'out.json', filters: [] }])
  web.internals.env.files = null
  web.run(`out = []; showOpenFilePicker().catch((e) => out.push(e.name, e instanceof DOMException))`)
  await web.wait(5)
  assert.deepEqual(web.json('out'), ['AbortError', true])
})

test('showDirectoryPicker: a directory handle over the picked folder (entries, get, create, remove, resolve); cancelled is an AbortError', async () => {
  using web = await page()
  const enc = (text: string) => new TextEncoder().encode(text)
  const files = new Map<string, Node>([
    ['/home/u/Notes', 'dir'],
    ['/home/u/Notes/a.md', enc('# a')],
    ['/home/u/Notes/sub', 'dir'],
    ['/home/u/Notes/sub/b.md', enc('b')],
    ['/home/u/Notes/link', 'link'],
  ])
  const c = chooser({ directory: '/home/u/Notes' }, files)
  web.internals.env.files = c.files
  web.run(`globalThis.out = []; (async () => {
    const dir = await showDirectoryPicker({ id: 'notes', mode: 'readwrite', startIn: 'documents' })
    out.push(dir.kind, dir.name, dir instanceof FileSystemDirectoryHandle, dir instanceof FileSystemHandle, Object.prototype.toString.call(dir))
    const seen = []
    for await (const [name, handle] of dir) seen.push(name + ':' + handle.kind)
    out.push(seen.sort().join())
    const keys = []; for await (const key of dir.keys()) keys.push(key)
    out.push(keys.sort().join())
    const a = await dir.getFileHandle('a.md')
    out.push(await (await a.getFile()).text())
    const sub = await dir.getDirectoryHandle('sub')
    out.push(JSON.stringify(await dir.resolve(await sub.getFileHandle('b.md'))), await dir.resolve(dir).then((r) => r.length), await sub.resolve(a))
    const made = await dir.getFileHandle('new.txt', { create: true })
    const w = await made.createWritable(); await w.write('fresh'); await w.close()
    const deeper = await sub.getDirectoryHandle('deeper', { create: true })
    out.push(deeper.kind, await made.isSameEntry(await dir.getFileHandle('new.txt')), await made.isSameEntry(a))
    for (const [what, call] of [
      ['missing', () => dir.getFileHandle('nope.md')],
      ['file as dir', () => dir.getDirectoryHandle('a.md')],
      ['dir as file', () => dir.getFileHandle('sub')],
      ['link', () => dir.getFileHandle('link')],
      ['bad name', () => dir.getFileHandle('../x')],
      ['not empty', () => dir.removeEntry('sub')],
      ['remove missing', () => dir.removeEntry('nope')],
    ]) await call().then(() => out.push(what + ' ok'), (e) => out.push(what + ' ' + e.name))
    await dir.removeEntry('sub', { recursive: true })
    await dir.removeEntry('a.md')
    out.push(await a.getFile().then(() => 'still', (e) => e.name))
    out.push(await dir.queryPermission({ mode: 'readwrite' }))
    const read = await showDirectoryPicker()
    out.push(await read.queryPermission({ mode: 'readwrite' }), await read.requestPermission({ mode: 'readwrite' }), await read.queryPermission())
    await read.getFileHandle('x.md', { create: true }).catch((e) => out.push('read-only create ' + e.name))
    await (await read.getFileHandle('new.txt')).createWritable().catch((e) => out.push('read-only write ' + e.name))
    await showDirectoryPicker({ mode: 'write' }).catch((e) => out.push('mode ' + e.name))
    await showDirectoryPicker({ id: 'no spaces' }).catch((e) => out.push('id ' + e.name))
  })().catch((e) => out.push('error ' + e.name + ' ' + e.message))`)
  await web.wait(10)
  assert.deepEqual(web.json('out'), [
    'directory', 'Notes', true, true, '[object FileSystemDirectoryHandle]',
    'a.md:file,sub:directory',
    'a.md,sub',
    '# a',
    '["sub","b.md"]', 0, null,
    'directory', true, false,
    'missing NotFoundError', 'file as dir TypeMismatchError', 'dir as file TypeMismatchError', 'link TypeMismatchError', 'bad name TypeError',
    'not empty InvalidModificationError', 'remove missing NotFoundError',
    'NotFoundError',
    'granted',
    'prompt', 'denied', 'granted',
    'read-only create NotAllowedError', 'read-only write NotAllowedError',
    'mode TypeError', 'id TypeError',
  ])
  assert.equal(new TextDecoder().decode(files.get('/home/u/Notes/new.txt') as Uint8Array), 'fresh')
  assert.deepEqual([...files.keys()].sort(), ['/home/u/Notes', '/home/u/Notes/link', '/home/u/Notes/new.txt'])
  assert.deepEqual(JSON.parse(JSON.stringify(c.asked)), [{ mode: 'readwrite' }, { mode: 'read' }])
  web.internals.env.files = null
  web.run(`out = []; showDirectoryPicker().catch((e) => out.push(e.name, e instanceof DOMException))`)
  await web.wait(5)
  assert.deepEqual(web.json('out'), ['AbortError', true])
})

test('navigator.storage: getDirectory() is a read-write root named "" from the page\'s file channel; persist and estimate', async () => {
  using web = await page()
  const files = new Map<string, Node>([['/opfs', 'dir']])
  web.internals.env.files = chooser({ private: '/opfs' }, files).files
  const out = await web.run<Promise<unknown>>(`(async () => {
    const root = await navigator.storage.getDirectory()
    const file = await root.getFileHandle('a.txt', { create: true })
    const w = await file.createWritable(); await w.write('private'); await w.close()
    const storage = navigator.storage
    return [root.name, root.kind, await root.queryPermission({ mode: 'readwrite' }), await (await file.getFile()).text(),
      await storage.persisted(), await storage.persist(), JSON.stringify(await storage.estimate()), storage instanceof StorageManager]
  })()`)
  assert.deepEqual(JSON.parse(JSON.stringify(out)), ['', 'directory', 'granted', 'private', true, true, '{"usage":0,"quota":0}', true])
  assert.equal(new TextDecoder().decode(files.get('/opfs/a.txt') as Uint8Array), 'private')
})

test('picked and dropped files: File.type is the type the host system gives the name, empty when it knows none', async () => {
  using web = await page()
  const enc = (text: string) => new TextEncoder().encode(text)
  const files = new Map<string, Node>([['/drop/photo.PNG', enc('PNG')], ['/drop/notes.md', enc('# n')], ['/drop/data.xyz', enc('x')]])
  web.internals.env.files = chooser({ open: ['/drop/photo.PNG', '/drop/data.xyz'] }, files).files
  const { handles } = web.internals
  const transfer = web.run<object>('globalThis.dt = new DataTransfer(); dt')
  for (const path of files.keys()) handles.transfer(transfer, null, handles.of({ name: path.slice('/drop/'.length), path }, 'file', 'read'))
  web.run(`globalThis.out = []
    globalThis.dropped = () => Promise.all([...dt.items].map(async (i) => (await (await i.getAsFileSystemHandle()).getFile()).type))`)
  web.run(`dropped().then((types) => out.push(types))`)
  await web.wait(5)
  const asked: string[] = []
  web.internals.env.fileType = (name) => {
    asked.push(name)
    return systemType(name)
  }
  web.run(`dropped().then((types) => out.push(types))
    .then(() => showOpenFilePicker({ multiple: true })).then((hs) => Promise.all(hs.map((h) => h.getFile())))
    .then((picked) => out.push(picked.map((f) => [f.name, f.type])))`)
  await web.wait(5)
  assert.deepEqual(web.json('out'), [
    ['', '', ''],
    ['image/png', 'text/markdown', ''],
    [['photo.PNG', 'image/png'], ['data.xyz', '']],
  ])
  assert.deepEqual(asked.sort(), ['data.xyz', 'data.xyz', 'notes.md', 'photo.PNG', 'photo.PNG'])
})

test('drops: files and getAsFileSystemHandle() give read-only handles; folders and strings come as items only', async () => {
  using web = await page()
  const enc = (text: string) => new TextEncoder().encode(text)
  const files = new Map<string, Node>([['/drop/a.txt', enc('alpha')], ['/drop/b.md', enc('# beta')], ['/drop/dir', 'dir'], ['/drop/dir/c.txt', enc('c')]])
  web.internals.env.files = chooser({}, files).files
  const { handles } = web.internals
  const transfer = web.run<object>('globalThis.dt = new DataTransfer(); dt.setData("text/uri-list", "file:///drop/a.txt"); dt')
  for (const [path, text] of [['/drop/a.txt', 'alpha'], ['/drop/b.md', '# beta']] as const) {
    const name = path.slice('/drop/'.length)
    const file = web.run<object>(`new File([${JSON.stringify(text)}], ${JSON.stringify(name)})`)
    handles.transfer(transfer, file, handles.of({ name, path }, 'file', 'read'))
  }
  handles.transfer(transfer, null, handles.of({ name: 'dir', path: '/drop/dir' }, 'directory', 'read'))
  web.run(`globalThis.out = []; (async () => {
    out.push([...dt.types], dt.files.length, [...dt.files].map((f) => f.name), dt.items.length)
    const items = [...dt.items]
    out.push(items.map((i) => i.kind), items.map((i) => i.getAsFile()?.name ?? null))
    const got = await Promise.all(items.map((i) => i.getAsFileSystemHandle()))
    out.push(got.map((h) => h && [h.kind, h.name, h instanceof FileSystemHandle]))
    out.push(await (await got[1].getFile()).text(), await (await got[2].getFile()).text())
    out.push(await got[1].queryPermission({ mode: 'readwrite' }), await got[1].queryPermission())
    out.push(await got[1].createWritable().then(() => 'writable', (e) => e.name))
    const names = []; for await (const [name, child] of got[3].entries()) names.push(name, child.kind)
    out.push(names, await got[3].getFileHandle('new.txt', { create: true }).then(() => 'created', (e) => e.name))
    const own = new DataTransfer(); own.items.add(new File(['x'], 'x.txt'))
    out.push(await own.items[Symbol.iterator]().next().value.getAsFileSystemHandle())
  })().catch((e) => out.push('error ' + e.name + ' ' + e.message))`)
  await web.wait(5)
  assert.deepEqual(web.json('out'), [
    ['text/uri-list', 'Files'], 2, ['a.txt', 'b.md'], 4,
    ['string', 'file', 'file', 'file'], [null, 'a.txt', 'b.md', null],
    [null, ['file', 'a.txt', true], ['file', 'b.md', true], ['directory', 'dir', true]],
    'alpha', '# beta',
    'prompt', 'granted',
    'NotAllowedError',
    ['c.txt', 'file'], 'NotAllowedError',
    null,
  ])
})

test('handles handed over for writing (open requests, pickers): createWritable writes back; read-only picks are refused', async () => {
  using web = await page()
  const files = new Map<string, Node>([['/home/u/doc.txt', new TextEncoder().encode('old')], ['/home/u/locked.txt', new TextEncoder().encode('ro')]])
  const c = chooser({ open: ['/home/u/locked.txt'] }, files)
  web.internals.env.files = { ...c.files, open: async () => [{ name: 'locked.txt', path: '/home/u/locked.txt', writable: false }] }
  const handle = web.internals.handles.of({ name: 'doc.txt', path: '/home/u/doc.txt' }, 'file', 'readwrite')
  ;(web.context as Record<string, unknown>)['given'] = handle
  web.run(`globalThis.out = []; (async () => {
    out.push(given instanceof FileSystemFileHandle, await given.queryPermission({ mode: 'readwrite' }))
    const w = await given.createWritable(); await w.write('new'); await w.close()
    const [locked] = await showOpenFilePicker()
    out.push(await locked.queryPermission({ mode: 'readwrite' }), await locked.createWritable().then(() => 'writable', (e) => e.name))
  })().catch((e) => out.push('error ' + e.name + ' ' + e.message))`)
  await web.wait(5)
  assert.deepEqual(web.json('out'), [true, 'granted', 'prompt', 'NotAllowedError'])
  assert.equal(new TextDecoder().decode(files.get('/home/u/doc.txt') as Uint8Array), 'new')
  const picked = JSON.parse(JSON.stringify(web.internals.handles.picked(handle)))
  assert.deepEqual(picked, { name: 'doc.txt', path: '/home/u/doc.txt', kind: 'file', mode: 'readwrite' })
  assert.equal(web.internals.handles.picked({ name: 'doc.txt', path: '/etc/passwd' }), null)
})

test('isSameEntry: one key is one entry; different keys ask the host; kinds and failures are never the same', async () => {
  using web = await page()
  const files = new Map<string, Node>([['lent-file:file', new TextEncoder().encode('psd')]])
  const c = chooser({ open: ['lent-file:file'], save: 'lent-file:file-2' }, files)
  const asked: string[] = []
  const one = new Set(['lent-file:file', 'lent-file:file-2', 'lent:work/poster.psd'])
  web.internals.env.files = {
    ...c.files,
    same: async (a: { path: string }, b: { path: string }, kind: string) => {
      asked.push(`${a.path} ${b.path} ${kind}`)
      if (b.path === 'lent-file:broken') throw Object.assign(new Error('gone'), { code: 'EACCES' })
      return one.has(a.path) && one.has(b.path)
    },
  }
  const handles = web.internals.handles
  const context = web.context as Record<string, unknown>
  context['inFolder'] = handles.of({ name: 'poster.psd', path: 'lent:work/poster.psd' }, 'file', 'read')
  context['folder'] = handles.of({ name: 'work', path: 'lent:work' }, 'directory', 'read')
  context['other'] = handles.of({ name: 'other.psd', path: 'lent-file:file-3' }, 'file', 'read')
  context['broken'] = handles.of({ name: 'poster.psd', path: 'lent-file:broken' }, 'file', 'read')
  web.run(`globalThis.out = []; (async () => {
    const [opened] = await showOpenFilePicker()
    const [again] = await showOpenFilePicker()
    const target = await showSaveFilePicker({ suggestedName: 'poster.psd' })
    out.push(await opened.isSameEntry(opened), await opened.isSameEntry(again))
    out.push(await opened.isSameEntry(target), await target.isSameEntry(inFolder), await opened.isSameEntry(other))
    out.push(await opened.isSameEntry(folder), await opened.isSameEntry(broken), await opened.isSameEntry({}))
  })().catch((e) => out.push('error ' + e.name + ' ' + e.message))`)
  await web.wait(10)
  assert.deepEqual(web.json('out'), [true, true, true, true, false, false, false, false])
  assert.deepEqual(asked, [
    'lent-file:file lent-file:file-2 file',
    'lent-file:file-2 lent:work/poster.psd file',
    'lent-file:file lent-file:file-3 file',
    'lent-file:file lent-file:broken file',
  ])
  web.internals.env.files = c.files
  web.run(`out = []; (async () => {
    const [a] = await showOpenFilePicker(); const b = await showSaveFilePicker()
    out.push(await a.isSameEntry(b), await a.isSameEntry(a))
  })()`)
  await web.wait(5)
  assert.deepEqual(web.json('out'), [false, true])
})

test('an opened file asks for write access with a user gesture; the save picker starts in a handle\'s folder', async () => {
  using web = await page()
  const files = new Map<string, Node>([['lent-file:file', new TextEncoder().encode('old')]])
  const c = chooser({ save: 'lent-file:file-2' }, files)
  const permits: string[] = []
  let allow = false
  web.internals.env.files = {
    ...c.files,
    open: async (options: unknown) => {
      c.asked.push(options)
      return [{ name: 'poster.psd', path: 'lent-file:file', writable: false }]
    },
    permit: async (file: { name: string }) => {
      permits.push(file.name)
      return allow
    },
  }
  web.run(`globalThis.out = []
    globalThis.step = async (what, run) => { try { out.push(what + ' ' + await run()) } catch (e) { out.push(what + ' ' + e.name) } }
    globalThis.ready = showOpenFilePicker({ startIn: 'documents' }).then(([h]) => (globalThis.opened = h))`)
  await web.wait(5)
  web.run(`step('query', () => opened.queryPermission({ mode: 'readwrite' }))
    .then(() => step('no gesture', () => opened.requestPermission({ mode: 'readwrite' })))`)
  await web.wait(5)
  web.internals.input.key('keydown', 's', 'KeyS')
  web.run(`step('denied', () => opened.requestPermission({ mode: 'readwrite' }))`)
  await web.wait(5)
  allow = true
  web.internals.input.key('keydown', 's', 'KeyS')
  web.run(`(async () => {
    await step('allowed', () => opened.requestPermission({ mode: 'readwrite' }))
    await step('query again', () => opened.queryPermission({ mode: 'readwrite' }))
    const w = await opened.createWritable(); await w.write('new'); await w.close()
    await step('save', async () => (await showSaveFilePicker({ suggestedName: 'copy.psd', startIn: opened })).name)
    await step('bad start', () => showSaveFilePicker({ startIn: 'home' }))
  })()`)
  await web.wait(10)
  assert.deepEqual(web.json('out'), [
    'query prompt', 'no gesture SecurityError', 'denied denied', 'allowed granted', 'query again granted', 'save lent-file:file-2', 'bad start TypeError',
  ])
  assert.deepEqual(permits, ['poster.psd', 'poster.psd'])
  assert.equal(new TextDecoder().decode(files.get('lent-file:file') as Uint8Array), 'new')
  assert.deepEqual(JSON.parse(JSON.stringify(c.asked)), [
    { multiple: false, directory: false, filters: [], startIn: 'documents' },
    { name: 'copy.psd', filters: [], startIn: 'lent-file:file' },
  ])
})

function rangedFiles(files: Map<string, Node>, calls: string[]) {
  const versions = new Map<string, number>()
  const open = new Map<string, { path: string; bytes: Uint8Array }>()
  const version = (path: string) => `v${versions.get(path) ?? 0}`
  const conflict = () => Object.assign(new Error('file changed'), { code: 'ECONFLICT' })
  return {
    touch: (path: string) => void versions.set(path, (versions.get(path) ?? 0) + 1),
    open,
    ranged: {
      wholeLimit: 16,
      chunkLimit: 8,
      readRange: async (file: { path: string }, offset: number, length: number, expected: string | null) => {
        const node = files.get(file.path)
        if (!ArrayBuffer.isView(node)) return null
        if (expected !== null && expected !== version(file.path)) throw conflict()
        calls.push(`read ${offset}+${length}`)
        const bytes = node.slice(Math.min(offset, node.length), Math.min(offset + length, node.length))
        return { bytes, size: node.length, lastModified: 1000, version: version(file.path) }
      },
      openWrite: async (file: { path: string }, keep: boolean) => {
        const node = files.get(file.path)
        const bytes = keep && ArrayBuffer.isView(node) ? node.slice() : new Uint8Array(0)
        const id = `w${open.size + 1}`
        open.set(id, { path: file.path, bytes })
        return { id, size: bytes.length }
      },
      writeChunk: async (id: string, offset: number, chunk: Uint8Array) => {
        if (chunk.length > 8) throw new Error('chunk too large')
        calls.push(`write ${offset}+${chunk.length}`)
        const session = open.get(id)!
        const grown = new Uint8Array(Math.max(session.bytes.length, offset + chunk.length))
        grown.set(session.bytes)
        grown.set(chunk, offset)
        session.bytes = grown
      },
      truncateWrite: async (id: string, size: number) => {
        const session = open.get(id)!
        const sized = new Uint8Array(size)
        sized.set(session.bytes.subarray(0, size))
        session.bytes = sized
      },
      commitWrite: async (id: string) => {
        const session = open.get(id)!
        files.set(session.path, session.bytes)
        open.delete(id)
      },
      abortWrite: async (id: string) => void open.delete(id),
    },
  }
}

test('a file read in ranges streams the pieces it read without copying them; a Blob in memory streams copies', async () => {
  using web = await page()
  const big = new Uint8Array(40).map((_, i) => 65 + (i % 26))
  const files = new Map<string, Node>([['/home/u/big.bin', big]])
  const r = rangedFiles(files, [])
  const reads: Uint8Array[] = []
  const readRange: typeof r.ranged.readRange = async (...args) => {
    const range = await r.ranged.readRange(...args)
    if (range) reads.push(range.bytes)
    return range
  }
  web.internals.env.files = { ...chooser({}, files).files, ranged: { ...r.ranged, readRange } }
  const bigHandle = web.internals.handles.of({ name: 'big.bin', path: '/home/u/big.bin' }, 'file', 'read')
  Object.assign(web.context as Record<string, unknown>, { reads, bigHandle })
  web.run(`globalThis.out = []; (async () => {
    const chunks = []
    for await (const chunk of (await bigHandle.getFile()).stream()) chunks.push(chunk)
    out.push(chunks.length, chunks.every((chunk) => reads.includes(chunk)))
    const blob = new Blob(['abc'])
    for await (const chunk of blob.stream()) chunk.fill(0)
    out.push(await blob.text())
  })().catch((e) => out.push('error ' + e.name + ' ' + e.message))`)
  await web.wait(20)
  assert.deepEqual(web.json('out'), [1, true, 'abc'])
})

test('file handles read large files in ranges and write them in chunks committed on close', async () => {
  using web = await page()
  const big = new Uint8Array(40).map((_, i) => 65 + (i % 26))
  const files = new Map<string, Node>([['/home/u/big.bin', big], ['/home/u/small.txt', new TextEncoder().encode('small')]])
  const calls: string[] = []
  const r = rangedFiles(files, calls)
  web.internals.env.files = { ...chooser({}, files).files, ranged: r.ranged }
  const handle = (path: string) => web.internals.handles.of({ name: path.split('/').pop()!, path }, 'file', 'readwrite')
  Object.assign(web.context as Record<string, unknown>, { bigHandle: handle('/home/u/big.bin'), smallHandle: handle('/home/u/small.txt') })
  web.run(`globalThis.out = []; (async () => {
    const file = await bigHandle.getFile()
    out.push(file.size, await file.slice(24, 30).text())
    const chunks = []
    for await (const chunk of file.stream()) chunks.push(chunk.length)
    out.push(chunks.join(','), (await file.text()).slice(0, 3), await new Response(file.slice(1, 4)).text())
    out.push(await (await smallHandle.getFile()).text())
    const w = await bigHandle.createWritable()
    await w.write('0123456789abcdefghij'); await w.write({ type: 'write', position: 24, data: new Blob(['XY']) })
    await w.close()
    const kept = await smallHandle.createWritable({ keepExistingData: true })
    await kept.truncate(3); await kept.write({ type: 'write', position: 5, data: '!' }); await kept.close()
    const dropped = await smallHandle.createWritable(); await dropped.write('gone'); await dropped.abort()
  })().catch((e) => out.push('error ' + e.name + ' ' + e.message))`)
  await web.wait(20)
  assert.deepEqual(web.json('out'), [40, 'YZABCD', '40', 'ABC', 'BCD', 'small'])
  assert.deepEqual(calls.filter((call) => call.startsWith('write')), ['write 0+8', 'write 8+8', 'write 16+4', 'write 24+2', 'write 5+1', 'write 0+4'])
  assert.equal(new TextDecoder().decode(files.get('/home/u/big.bin') as Uint8Array), '0123456789abcdefghij\0\0\0\0XY')
  assert.equal(new TextDecoder().decode(files.get('/home/u/small.txt') as Uint8Array), 'sma\0\0!')
  assert.equal(r.open.size, 0)
  ;(web.context as Record<string, unknown>)['touch'] = () => r.touch('/home/u/big.bin')
  web.run(`out = []; bigHandle.getFile().then(async (file) => {
    out.push(await file.slice(0, 2).text())
    touch()
    await file.text().catch((e) => out.push(e.name))
  })`)
  await web.wait(10)
  assert.deepEqual(web.json('out'), ['01', 'NotReadableError'])
})

const ECHO = `(() => {
  const backend = globalThis.backend = { calls: [], sent: [], closed: [] }
  const dec = new TextDecoder()
  let next = 1
  __acdeDom.installBackendTransport({
    port: 3000,
    request(port, method, path, headers, body, on) {
      const id = next++
      backend.calls.push({ method, path, headers: Object.fromEntries(headers), body: body ? dec.decode(body) : null, length: body ? body.length : null })
      setTimeout(() => { on({ type: 'head', status: 200, statusText: 'OK', headers: [] }); on({ type: 'end' }) }, 1)
      return id
    },
    abort() {},
    websocket(port, path, headers, protocols, on) {
      const id = next++
      setTimeout(() => on({ type: 'open', protocol: '', extensions: '' }), 1)
      return id
    },
    send(id, data) { backend.sent.push(typeof data === 'string' ? data : dec.decode(data)) },
    close(id, code, reason) { backend.closed.push([backend.sent.length, code ?? null, reason ?? null]) },
  })
})()`

test('on-demand Files (and their slices) are bodies like any Blob: fetch, Request / Response, FormData, XHR, blob: URLs, WebSocket', async () => {
  using web = await page()
  const big = new Uint8Array(40).map((_, i) => 65 + (i % 26))
  const files = new Map<string, Node>([['/home/u/big.bin', big]])
  const calls: string[] = []
  const r = rangedFiles(files, calls)
  web.internals.env.files = { ...chooser({}, files).files, ranged: r.ranged }
  ;(web.context as Record<string, unknown>)['bigHandle'] = web.internals.handles.of({ name: 'big.bin', path: '/home/u/big.bin' }, 'file', 'read')
  web.run(ECHO)
  web.run(`globalThis.out = {}; (async () => {
    const file = await bigHandle.getFile()
    const chunk = file.slice(8, 24, 'application/x-part')
    await fetch('/upload', { method: 'POST', body: chunk })
    await fetch(new Request('/upload', { method: 'PUT', body: file.slice(0, 4) }))
    out.response = [await new Response(file.slice(30)).text(), new Response(chunk).headers.get('content-type')]
    const form = new FormData()
    form.append('name', 'big')
    form.append('file', file.slice(0, 5), 'part.bin')
    await fetch('/form', { method: 'POST', body: form })
    await new Promise((resolve) => { const x = new XMLHttpRequest(); x.open('POST', '/xhr'); x.onloadend = resolve; x.send(file.slice(26, 30)) })
    const url = globalThis.imageUrl = URL.createObjectURL(file)
    const got = await fetch(url)
    out.blobUrl = [got.status, got.headers.get('content-length'), got.headers.get('content-type'), (await got.text()).slice(0, 4)]
    out.xhrBlobUrl = await new Promise((resolve) => {
      const x = new XMLHttpRequest(); x.open('GET', url); x.onload = () => resolve([x.status, x.responseText.length]); x.send()
    })
    const ws = new WebSocket('/ws')
    await new Promise((resolve) => { ws.onopen = resolve })
    ws.send('first')
    ws.send(file.slice(0, 3))
    ws.send('third')
    out.buffered = ws.bufferedAmount
    ws.close(1000, 'done')
    out.queued = backend.sent.slice()
    await new Promise((resolve) => setTimeout(resolve, 10))
    out.ws = [backend.sent, backend.closed, ws.bufferedAmount]
  })().catch((e) => out.error = e.name + ' ' + e.message)`)
  await web.wait(40)
  const calls_ = web.json<{ method: string; path: string; headers: Record<string, string>; body: string; length: number }[]>('backend.calls')
  const [post, put, form, xhr] = calls_
  assert.equal(web.json('out.error ?? null'), null)
  assert.deepEqual([post!.method, post!.body, post!.length, post!.headers['content-type']], ['POST', 'IJKLMNOPQRSTUVWX', 16, 'application/x-part'])
  assert.deepEqual([put!.method, put!.body, put!.headers['content-type'] ?? null], ['PUT', 'ABCD', null])
  assert.match(form!.headers['content-type']!, /^multipart\/form-data; boundary=----acdeFormBoundary[0-9a-f]{24}$/)
  const boundary = form!.headers['content-type']!.split('boundary=')[1]
  assert.equal(form!.body, [
    `--${boundary}\r\nContent-Disposition: form-data; name="name"\r\n\r\nbig\r\n`,
    `--${boundary}\r\nContent-Disposition: form-data; name="file"; filename="part.bin"\r\nContent-Type: application/octet-stream\r\n\r\nABCDE\r\n`,
    `--${boundary}--\r\n`,
  ].join(''))
  assert.deepEqual([xhr!.method, xhr!.body], ['POST', 'ABCD'])
  assert.deepEqual(web.json('out.response'), ['EFGHIJKLMN', 'application/x-part'])
  assert.deepEqual(web.json('out.blobUrl'), [200, '40', '', 'ABCD'])
  assert.deepEqual(web.json('out.xhrBlobUrl'), [200, 40])
  assert.deepEqual(web.json('out.buffered'), 8)
  assert.deepEqual(web.json('out.queued'), ['first'])
  assert.deepEqual(web.json('out.ws'), [['first', 'ABC', 'third'], [[3, 1000, 'done']], 0])
  const image = web.run<string>('imageUrl')
  web.dom.loader!(900, image, 'image', '')
  for (let i = 0; i < 50 && !web.dom.loads.has(900); i++) await web.wait(2)
  assert.equal(new TextDecoder().decode(web.dom.loads.get(900)!).slice(0, 4), 'ABCD')
})

test('a WebSocket whose queued Blob cannot be read fails the connection; sends after it are dropped', async () => {
  using web = await page()
  const big = new Uint8Array(40).fill(65)
  const files = new Map<string, Node>([['/home/u/big.bin', big]])
  const r = rangedFiles(files, [])
  web.internals.env.files = { ...chooser({}, files).files, ranged: r.ranged }
  ;(web.context as Record<string, unknown>)['bigHandle'] = web.internals.handles.of({ name: 'big.bin', path: '/home/u/big.bin' }, 'file', 'read')
  ;(web.context as Record<string, unknown>)['touch'] = () => r.touch('/home/u/big.bin')
  web.run(ECHO)
  web.run(`globalThis.out = {}; (async () => {
    const file = await bigHandle.getFile()
    touch()
    const ws = new WebSocket('/ws')
    await new Promise((resolve) => { ws.onopen = resolve })
    const events = []
    ws.onerror = () => events.push('error')
    const closed = new Promise((resolve) => { ws.onclose = (e) => resolve([e.code, e.wasClean]) })
    ws.send(file)
    ws.send('after')
    out.close = await closed
    out.rest = [events, backend.sent, ws.readyState]
  })().catch((e) => out.error = e.name + ' ' + e.message)`)
  await web.wait(20)
  assert.deepEqual(web.json('out'), { close: [1006, false], rest: [['error'], [], 3] })
})
