import assert from 'node:assert/strict'
import { describe, test } from 'node:test'
import { bindNatives } from '../../page/src/sys/natives.ts'
import type { AppearanceChange, AppearancePortal } from '../src/app/appearance.ts'
import { SessionAppearance, checkLockLook, checkThemes, mergedAppearance } from '../src/local/appearance.ts'

bindNatives({
  host: { logEnabled: () => false, log: () => {} },
  sys: {
    platform: 'darwin', argv: [], pid: 4242, env: () => ({}), stderr: () => {}, homedir: () => '/home/dev',
    stat: (path: string) => (path === '/pics/lock.png' ? { isFile: true, isDirectory: false, isSymbolicLink: false, size: 1, mtimeMs: 1, mode: 0o644 } : null),
  },
} as never)

const NONE = { scheme: null, accent: null, contrast: null, reducedMotion: null, glass: null, reducedTransparency: null } as const
const tick = () => new Promise((resolve) => setTimeout(resolve, 0))

class FakePortal implements AppearancePortal {
  #watch: ((change: AppearanceChange) => void) | null = null
  opens = 0
  constructor(readonly now: { dark: boolean; accent: string | null; glass: number; reducedTransparency: boolean; reducedMotion: boolean }) {}

  async open() {
    this.opens++
    return {
      dark: async () => this.now.dark,
      accent: async () => this.now.accent,
      walls: async () => ({ wallTones: { 'eDP-1': 'dark' as const }, primaryOutput: 'eDP-1' }),
      glass: async () => ({ glass: this.now.glass, reducedTransparency: this.now.reducedTransparency, reducedMotion: this.now.reducedMotion }),
      watch: (callback: (change: AppearanceChange) => void) => void (this.#watch = callback),
    }
  }

  change(change: AppearanceChange): void {
    Object.assign(this.now, change)
    this.#watch?.(change)
  }
}

async function opened(appearance: SessionAppearance, owner: number) {
  const heard: AppearanceChange[] = []
  const portal = await appearance.portalFor(owner).open()
  portal.watch((change) => heard.push(change))
  const now = { dark: await portal.dark(), accent: await portal.accent(), ...(await portal.glass()), ...(await portal.walls()) }
  return { heard, now }
}

function store(text: string | null = null) {
  const kept = { text }
  return { kept, store: { read: () => kept.text, write: (next: string) => void (kept.text = next) } }
}

describe('backend.setAppearance in the local session (#57): the same keys and refusals as acdes', () => {
  test('only the keys given change; null clears one; a wrong value is a 400 naming the key', () => {
    const one = mergedAppearance(NONE, { scheme: 'dark', accent: '#FF6F59', glass: 'tinted', reducedTransparency: true })
    assert.deepEqual(one, { ...NONE, scheme: 'dark', accent: '#ff6f59', glass: 2, reducedTransparency: true })
    assert.deepEqual(mergedAppearance(one, { accent: null, contrast: false }), { ...one, accent: null, contrast: false })
    const refusals: [unknown, RegExp][] = [
      [{ scheme: 'auto' }, /scheme is "light" or "dark" or null/],
      [{ accent: 'red' }, /accent is a color #rrggbb or null/],
      [{ glass: 'frosted' }, /glass is one of "clear", "medium", "tinted" or null/],
      [{ reducedMotion: 1 }, /reducedMotion is true or false or null/],
      ['dark', /takes an object/],
    ]
    for (const [given, message] of refusals) assert.throws(() => mergedAppearance(one, given), { status: 400, code: 'bad_request', message } as never)
  })

  test('without a host setting the session value is what pages see; it reaches every page that watches, once per change', async () => {
    const { kept, store: saved } = store()
    const appearance = new SessionAppearance(saved, undefined, () => {})
    const desk = await opened(appearance, 1)
    const app = await opened(appearance, 2)
    assert.deepEqual(desk.now, { dark: false, accent: null, glass: 0, reducedTransparency: false, reducedMotion: false, wallTones: {}, primaryOutput: null })
    appearance.set({ scheme: 'dark', accent: '#3366FF', glass: 'medium', reducedTransparency: false })
    appearance.set({ scheme: 'dark' })
    assert.deepEqual(desk.heard, [{ dark: true, accent: '#3366ff', glass: 1 }])
    assert.deepEqual(app.heard, desk.heard)
    assert.deepEqual(JSON.parse(kept.text!), { scheme: 'dark', accent: '#3366ff', contrast: null, reducedMotion: null, glass: 'medium', reducedTransparency: false, wallTones: {} })
    appearance.forget(2)
    appearance.set({ scheme: 'light' })
    assert.deepEqual(desk.heard.at(-1), { dark: false })
    assert.equal(app.heard.length, 1, 'a closed page hears nothing more')
  })

  test('a kept choice applies from the start, so the desktop does not open light and turn dark', async () => {
    const { store: saved } = store(JSON.stringify({ scheme: 'dark', accent: '#112233', glass: 'tinted', reducedTransparency: true }))
    const { now } = await opened(new SessionAppearance(saved, undefined, () => {}), 1)
    assert.deepEqual([now.dark, now.accent, now.glass, now.reducedTransparency], [true, '#112233', 2, true])
    const broken = await opened(new SessionAppearance(store('{').store, undefined, () => {}), 1)
    assert.equal(broken.now.dark, false, 'an unreadable file is no choice')
  })

  test('on a host with its own setting: what the backend chose wins, null follows the host again, host changes pass for the rest', async () => {
    const host = new FakePortal({ dark: true, accent: '#aa0000', glass: 0, reducedTransparency: false, reducedMotion: true })
    const appearance = new SessionAppearance(null, host, () => {})
    const desk = await opened(appearance, 1)
    const app = await opened(appearance, 2)
    assert.equal(host.opens, 1, 'the host setting is opened once for the whole session')
    assert.deepEqual(desk.now, { dark: true, accent: '#aa0000', glass: 0, reducedTransparency: false, reducedMotion: true, wallTones: { 'eDP-1': 'dark' }, primaryOutput: 'eDP-1' })
    appearance.set({ scheme: 'light', accent: '#00aa00' })
    host.change({ dark: false, accent: '#0000aa' })
    host.change({ reducedMotion: false, wallTones: { 'eDP-1': 'light' } })
    appearance.set({ scheme: null })
    host.change({ dark: true })
    assert.deepEqual(desk.heard, [
      { dark: false, accent: '#00aa00' },
      { reducedMotion: false, wallTones: { 'eDP-1': 'light' } },
      { dark: true },
    ])
    assert.deepEqual(app.heard, desk.heard)
    await tick()
  })
})

describe('wall tones on the host (#57): what setWallImage read of the wallpaper, kept, reaching every page', () => {
  test('the session\'s own tone of a screen wins over the host\'s, is kept, and the primary screen is the host window', async () => {
    const { kept, store: saved } = store()
    const host = new FakePortal({ dark: false, accent: null, glass: 0, reducedTransparency: false, reducedMotion: false })
    const appearance = new SessionAppearance(saved, host, () => {}, () => 'host')
    const desk = await opened(appearance, 1)
    assert.deepEqual([desk.now.wallTones, desk.now.primaryOutput], [{ 'eDP-1': 'dark' }, 'host'])
    appearance.wallTone('host', 'light')
    appearance.wallTone('host', 'light')
    assert.deepEqual(desk.heard, [{ wallTones: { 'eDP-1': 'dark', host: 'light' } }])
    assert.deepEqual(JSON.parse(kept.text!).wallTones, { host: 'light' })
    const again = await opened(new SessionAppearance(store(kept.text).store, undefined, () => {}, () => 'host'), 1)
    assert.deepEqual(again.now.wallTones, { host: 'light' }, 'read back at the next start')
  })

  test('no picture makes the tone unknown, kept and told once; unknown again changes nothing', async () => {
    const { kept, store: saved } = store()
    let writes = 0
    const counted = {
      read: saved.read,
      write: (next: string) => {
        writes++
        saved.write(next)
      },
    }
    const appearance = new SessionAppearance(counted, undefined, () => {}, () => 'host')
    const desk = await opened(appearance, 1)
    appearance.wallTone('host', 'dark')
    appearance.wallTone('host', null)
    const written = writes
    appearance.wallTone('host', null)
    assert.deepEqual(desk.heard, [{ wallTones: { host: 'dark' } }, { wallTones: { host: null } }])
    assert.equal(writes, written, 'not written again')
    assert.deepEqual(JSON.parse(kept.text!).wallTones, { host: null })
  })
})

describe('backend.setThemes and backend.setLockLook on the host: checked as acdes checks them; nothing on a host shows them', () => {
  test('setThemes takes theme folder names and a cursor size', () => {
    assert.equal(checkThemes({ icons: 'Dopame', cursors: null, cursorSize: 32, sounds: 'freedesktop' }), null)
    assert.equal(checkThemes({}), null)
    for (const given of [{ icons: '../x' }, { icons: '.hidden' }, { sounds: '' }, { cursors: 'a\u0007' }, { icons: 'x'.repeat(129) }]) {
      assert.throws(() => checkThemes(given), { status: 400, message: /theme's folder name/ } as never)
    }
    assert.throws(() => checkThemes({ cursorSize: 7 }), { status: 400, message: /cursorSize is 8 to 256 or null/ } as never)
    assert.throws(() => checkThemes(null), { status: 400, message: /takes an object/ } as never)
  })

  test('setLockLook takes an image file, a colour and a count', () => {
    assert.equal(checkLockLook({ wallpaper: '/pics/lock.png', accent: '#FF6F59' }), null)
    assert.equal(checkLockLook({ pending: 2 }), null)
    assert.throws(() => checkLockLook({ wallpaper: '/pics/missing.png' }), { status: 400, message: /absolute path of an image file/ } as never)
    assert.throws(() => checkLockLook({ wallpaper: 'lock.png' }), { status: 400 } as never)
    assert.throws(() => checkLockLook({ accent: 'red' }), { status: 400, message: /colour like #FF6F59/ } as never)
    assert.throws(() => checkLockLook({ pending: -1 }), { status: 400, message: /pending is a count/ } as never)
  })
})
