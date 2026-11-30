import assert from 'node:assert/strict'
import { describe, test } from 'node:test'
import { bindNatives } from '../../page/src/sys/natives.ts'
import { LocalWallpapers, wallpaperId, type WallpaperAsk } from '../src/local/wallpapers.ts'

bindNatives({
  host: { logEnabled: () => false, log: () => {} },
  sys: { platform: 'darwin', argv: [], pid: 4242, env: () => ({}), stderr: () => {}, homedir: () => '/home/me' },
} as never)

const INSTALLED = '/home/me/.local/share/acde/packages/dopame'
const FOLDERS = new Set(['/pkg', '/pkg/dist/wallpaper', '/pkg/dist/wallpapers', INSTALLED, `${INSTALLED}/dist/wallpaper`, `${INSTALLED}/dist/wallpapers`, '/home/me/.local/share/acde/packages', '/home/me/Pictures', '/home/me/.cache', '/usr/share/backgrounds', '/home/me', '/etc'])
const FILES = new Set(['/pkg/dist/wallpaper/index.html', '/pkg/dist/wallpapers/Rise.jpg', `${INSTALLED}/dist/wallpapers/Rise.jpg`, `${INSTALLED}/dist/wallpaper/index.html`, '/home/me/Pictures/sea.jpg', '/etc/passwd'])
const LINKS: Record<string, string> = { '/home/me/sea-link.jpg': '/home/me/Pictures/sea.jpg', '/home/me/escape': '/etc', '/link/me': '/home/me' }

class FakePage {
  closed = 0
  readonly seen: boolean[] = []
  close(): void {
    this.closed++
  }
  visible(on: boolean): void {
    this.seen.push(on)
  }
}

function wallpapers(home = '/home/me', pkg = '/pkg') {
  const started: { ask: WallpaperAsk; page: FakePage; ready: () => void; ended: () => void }[] = []
  const told: Record<string, unknown>[] = []
  const toned: [string, unknown][] = []
  const asked: [string, unknown][] = []
  const walls = new LocalWallpapers({
    inks: (path, areas) => {
      asked.push([path, areas])
      return Promise.resolve<Record<string, 'dark' | 'light' | null>>(path.endsWith('sea.jpg') ? { '': 'light', clock: 'dark', corner: null } : {})
    },
    toned: (output, tone) => void toned.push([output, tone]),
    outputs: () => ['host'],
    files: {
      realpath: (path) => {
        const real = LINKS[path] ?? path
        return FOLDERS.has(real) || FILES.has(real) ? real : null
      },
      isDirectory: (path) => FOLDERS.has(path),
      isFile: (path) => FILES.has(path),
    },
    home,
    trusted: () => [pkg],
    start: (ask, ready, ended) => {
      const page = new FakePage()
      started.push({ ask, page, ready, ended })
      return page
    },
    tell: (event) => void told.push(event),
  })
  return { walls, started, told, toned, asked }
}

const page = { output: 'host', dir: '/pkg/dist/wallpaper', entry: 'index.html' }

describe('backend.openWallpaper and its friends in the local session (#57): the host window is one screen', () => {
  test('a page per screen: shown once it is ready; a new one replaces it (gone, replaced); close ends it (gone, closed)', () => {
    const { walls, started, told } = wallpapers()
    assert.equal(walls.open({ ...page, data: { tone: 'me' } }), null)
    assert.deepEqual(started[0]!.ask, { output: 'host', id: 'wallpaper-host', dir: '/pkg/dist/wallpaper', entry: 'index.html', data: { tone: 'me' }, media: null })
    assert.deepEqual(told, [], 'not shown before window.ready')
    started[0]!.ready()
    started[0]!.ready()
    walls.open(page)
    assert.equal(started[0]!.page.closed, 1)
    started[0]!.ended()
    started[1]!.ready()
    walls.close({ output: 'host' })
    assert.equal(started[1]!.page.closed, 1)
    started[1]!.ended()
    assert.deepEqual(told, [
      { type: 'wallpaper', output: 'host', state: 'shown' },
      { type: 'wallpaper', output: 'host', state: 'gone', reason: 'replaced' },
      { type: 'wallpaper', output: 'host', state: 'shown' },
      { type: 'wallpaper', output: 'host', state: 'gone', reason: 'closed' },
    ])
    assert.throws(() => walls.close({ output: 'host' }), { status: 404 } as never)
  })

  test('a page that ends by itself is gone (closed), so the backend can open it again', () => {
    const { walls, started, told } = wallpapers()
    walls.open(page)
    started[0]!.ended()
    assert.deepEqual(told, [{ type: 'wallpaper', output: 'host', state: 'gone', reason: 'closed' }])
  })

  test('pause reaches the page once it is ready, is kept across a new page, and close forgets it', () => {
    const { walls, started } = wallpapers()
    walls.open(page)
    walls.pause({ output: 'host', paused: true })
    assert.deepEqual(started[0]!.page.seen, [], 'nothing before the page is ready')
    started[0]!.ready()
    walls.pause({ output: 'host', paused: false })
    walls.pause({ output: 'host', paused: false })
    walls.pause({ output: 'host', paused: true })
    assert.deepEqual(started[0]!.page.seen, [false, true, false])
    walls.open(page)
    started[1]!.ready()
    assert.deepEqual(started[1]!.page.seen, [false], 'a new page on a paused screen starts paused')
    walls.close({ output: 'host' })
    walls.open(page)
    started[2]!.ready()
    assert.deepEqual(started[2]!.page.seen, [])
    assert.throws(() => walls.pause({ output: 'host', paused: 'yes' }), { status: 400 } as never)
    walls.close({ output: 'host' })
    assert.throws(() => walls.pause({ output: 'host', paused: true }), { status: 404 } as never)
  })

  test('the screen, the folder and the entry are checked as acdes checks them', () => {
    const { walls, started } = wallpapers()
    const refusals: [unknown, number][] = [
      [{ ...page, output: '' }, 400],
      [{ ...page, output: 'x'.repeat(65) }, 400],
      [{ ...page, output: 'HDMI-A-1' }, 404],
      [{ ...page, dir: 'dist/wallpaper' }, 400],
      [{ ...page, dir: '/pkg/missing' }, 400],
      [{ ...page, entry: '../index.html' }, 400],
      [{ ...page, entry: '/pkg/dist/wallpaper/index.html' }, 400],
      [{ ...page, entry: 'missing.html' }, 400],
      ['host', 400],
    ]
    for (const [given, status] of refusals) assert.throws(() => walls.open(given), { status } as never, JSON.stringify(given))
    assert.equal(started.length, 0)
    assert.throws(() => walls.window({ output: 'host', window: 3 }), { status: 503 } as never)
  })

  test('media is lent only to pages of the desktop package, only from home (no hidden folders) or system data, by its real path', () => {
    const { walls, started } = wallpapers()
    walls.open({ ...page, media: '/home/me/sea-link.jpg' })
    walls.open({ ...page, media: '/usr/share/backgrounds' })
    assert.deepEqual(started.map((s) => s.ask.media), ['/home/me/Pictures', '/usr/share/backgrounds'], 'a file lends its folder')
    const refusals: [unknown, number][] = [
      [{ ...page, media: '/home/me/.cache' }, 403],
      [{ ...page, media: '/home/me' }, 403],
      [{ ...page, media: '/home/me/escape' }, 403],
      [{ ...page, media: '/home/me/gone.jpg' }, 400],
      [{ ...page, media: 'Pictures' }, 400],
      [{ ...page, dir: '/home/me/Pictures', entry: 'sea.jpg', media: '/home/me/Pictures' }, 403],
    ]
    for (const [given, status] of refusals) assert.throws(() => walls.open(given), { status } as never, JSON.stringify(given))
  })

  test("media is lent from the desktop package's own folders, wherever the package is installed", () => {
    const { walls, started } = wallpapers()
    walls.open({ ...page, media: '/pkg/dist/wallpapers/Rise.jpg' })
    assert.deepEqual(started.map((s) => s.ask.media), ['/pkg/dist/wallpapers'], 'outside home, beside an app bundle in /Applications')
    const installed = wallpapers('/home/me', INSTALLED)
    const own = { output: 'host', dir: `${INSTALLED}/dist/wallpaper`, entry: 'index.html' }
    installed.walls.open({ ...own, media: `${INSTALLED}/dist/wallpapers/Rise.jpg` })
    assert.deepEqual(installed.started.map((s) => s.ask.media), [`${INSTALLED}/dist/wallpapers`], 'under a hidden folder of home')
    assert.throws(() => installed.walls.open({ ...own, media: '/home/me/.local/share/acde/packages' }), { status: 403 } as never, 'not the folder around it')
    assert.throws(() => walls.open({ ...page, media: '/home/me/.cache' }), { status: 403 } as never, 'other hidden folders stay refused')
  })

  test('setWallImage reads how light the picture is (a light ink means a dark picture), keeps it for the screen and answers it', async () => {
    const { walls, toned, asked } = wallpapers()
    const answer = await walls.image({ output: 'host', path: '/home/me/Pictures/sea.jpg', areas: { clock: [0.3, 0.2, 0.4, 0.2], corner: [0.7, 0.88, 0.3, 0.12] } })
    assert.deepEqual(answer, { tone: 'dark', areas: { clock: 'light', corner: null } })
    assert.deepEqual(asked, [['/home/me/Pictures/sea.jpg', { clock: [0.3, 0.2, 0.4, 0.2], corner: [0.7, 0.88, 0.3, 0.12] }]])
    assert.deepEqual(toned, [['host', 'dark']])
    assert.deepEqual(await walls.image({ output: 'host', path: '/etc/passwd' }), { tone: null, areas: {} }, 'unreadable: no tone')
    const refusals: unknown[] = [
      { output: 'host' },
      { output: 'host', path: 'sea.jpg' },
      { output: 'host', path: '/home/me/Pictures' },
      { output: '', path: '/etc/passwd' },
      { output: 'host', path: '/etc/passwd', areas: { clock: [0.5, 0, 0.6, 1] } },
      { output: 'host', path: '/etc/passwd', areas: { '': [0, 0, 1, 1] } },
      { output: 'host', path: '/etc/passwd', areas: [] },
    ]
    for (const given of refusals) await assert.rejects(walls.image(given), { status: 400 } as never, JSON.stringify(given))
  })

  test('setWallImage with a null path is no picture: the tone is unknown at once, nothing is read', async () => {
    const { walls, toned, asked } = wallpapers()
    assert.deepEqual(await walls.image({ output: 'host', path: null, areas: { clock: [0, 0, 1, 1] } }), { tone: null, areas: {} })
    assert.deepEqual(toned, [['host', null]])
    assert.deepEqual(asked, [], 'no picture to read')
  })

  test('a home folder reached through a link (macOS /tmp is /private/tmp) still lends what is inside it', () => {
    const { walls, started } = wallpapers('/link/me')
    walls.open({ ...page, media: '/home/me/Pictures/sea.jpg' })
    assert.deepEqual(started.map((s) => s.ask.media), ['/home/me/Pictures'])
  })

  test('page names follow acdes: the screen name lower-cased, other characters as -', () => {
    assert.equal(wallpaperId('HDMI-A-1'), 'wallpaper-hdmi-a-1')
    assert.equal(wallpaperId('host'), 'wallpaper-host')
  })
})
