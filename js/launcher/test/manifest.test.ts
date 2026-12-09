import assert from 'node:assert/strict'
import { describe, test } from 'node:test'
import { API_LEVEL, MIN_API_LEVEL, Manifest, platformSupport, type PackageManifest } from '@acde/api/manifest'

const files = new Set(['desktop/index.html', 'desktop/lock.html', 'dist/backend/main.js'])

function errors(desktop: Record<string, unknown>, isFile: ((path: string) => boolean) | undefined = (path) => files.has(path)): string[] {
  const manifest = { apiLevel: API_LEVEL, desktops: [{ id: 'dopame', name: 'Dopame', ...desktop }] } as unknown as PackageManifest
  return Manifest.check(manifest, () => true, () => true, isFile).errors
}

describe('the manager\'s own modules', () => {
  const app = { id: 'notes', label: 'Notes', capabilities: {}, services: [] } as unknown as Parameters<typeof Manifest.importRule>[1]

  test('icons and sounds are given to every app page, with no capability or service listed', () => {
    for (const name of ['icons', 'sounds']) {
      assert.equal(Manifest.importRule(name, app, { system: false }).allowed, true, name)
      assert.notEqual(Manifest.reserved(name), null, name)
    }
    assert.equal(Manifest.importRule('clock', app, { system: false }).allowed, false)
  })
})

describe('the lock entry of a desktop', () => {
  test('is optional, and checked as the entry is: a path inside the package that is there', () => {
    assert.deepEqual(errors({ entry: 'desktop/index.html' }), [])
    assert.deepEqual(errors({ entry: 'desktop/index.html', lock: 'desktop/lock.html' }), [])
    assert.deepEqual(errors({ entry: 'desktop/index.html', lock: 'desktop/missing.html' }), ['desktop "dopame": no lock desktop/missing.html'])
    assert.deepEqual(errors({ entry: 'desktop/gone.html' }), ['desktop "dopame": no entry desktop/gone.html'])
  })

  test('outside the package or not a string is refused, with or without a file check', () => {
    for (const lock of ['/etc/lock.html', '../lock.html', 'desktop/../../lock.html', '', 3]) {
      const found = errors({ entry: 'desktop/index.html', lock }, undefined)
      assert.equal(found.length, 1, String(lock))
      assert.match(found[0]!, /desktop "dopame": lock must be a path inside the package/)
    }
  })
})

describe('the icon of a desktop', () => {
  const entry = { entry: 'desktop/index.html' }
  const withIcon = (path: string) => (file: string) => files.has(file) || file === path

  test('is optional: an .svg or .png inside the package that is there', () => {
    assert.deepEqual(errors(entry), [])
    assert.deepEqual(errors({ ...entry, icon: 'desktop/icon.svg' }, withIcon('desktop/icon.svg')), [])
    assert.deepEqual(errors({ ...entry, icon: 'dist/Icon.PNG' }, withIcon('dist/Icon.PNG')), [])
    assert.deepEqual(errors({ ...entry, icon: 'desktop/gone.svg' }), ['desktop "dopame": no icon desktop/gone.svg'])
  })

  test('outside the package, another kind of file or not a string is refused, with or without a file check', () => {
    for (const icon of ['/usr/share/icons/dopame.svg', '../icon.svg', 'desktop/../../icon.png', 'desktop/icon.jpg', 'system-file-manager', '', 3]) {
      const found = errors({ ...entry, icon }, undefined)
      assert.equal(found.length, 1, String(icon))
      assert.match(found[0]!, /desktop "dopame": icon must be a \.svg or \.png inside the package/)
    }
  })
})

describe('the backend of a desktop', () => {
  const entry = { entry: 'desktop/index.html' }

  test('is a systemd unit template ending in @, without a slash', () => {
    assert.deepEqual(errors({ ...entry, backend: { unit: 'acdes-session-agent@' } }), [])
    for (const backend of [{ unit: 'acdes-session-agent' }, { unit: 'a/b@' }, { unit: '@' }, { unit: 3 }, 'acdes-session-agent@', []]) {
      const found = errors({ ...entry, backend })
      assert.equal(found.length, 1, JSON.stringify(backend))
      assert.match(found[0]!, /desktop "dopame": backend is \{unit, program\?\}/)
    }
  })

  test('may name the program Bun runs where there is no systemd, a module inside the package', () => {
    const unit = 'acdes-session-agent@'
    assert.deepEqual(errors({ ...entry, backend: { unit, program: { entry: 'dist/backend/main.js', args: ['serve'] } } }), [])
    assert.deepEqual(Manifest.desktopBackend({ unit, program: { entry: 'dist/backend/main.js' } }), { unit, program: { entry: 'dist/backend/main.js', args: [] } })
    assert.deepEqual(errors({ ...entry, backend: { unit, program: { entry: 'dist/backend/gone.js' } } }), ['desktop "dopame": no backend.program.entry dist/backend/gone.js'])
    const outside = ['/usr/lib/dopame/backend/main.js', '../backend/main.js', 'dist/../../main.js', '', 3]
    const shapes = [{ entry: 'dist/backend/main.js', args: 'serve' }, { entry: 'dist/backend/main.js', args: [1] }, 'dist/backend/main.js', []]
    for (const program of [...outside.map((path) => ({ entry: path })), ...shapes]) {
      const found = errors({ ...entry, backend: { unit, program } })
      assert.equal(found.length, 1, JSON.stringify(program))
      assert.match(found[0]!, /desktop "dopame": backend.program is \{entry, args\?\}/)
    }
    assert.match(errors({ ...entry, backend: { program: { entry: 'dist/backend/main.js' } } })[0]!, /backend is \{unit, program\?\}/, 'unit stays required')
  })

  test('a service role is a name, and a role without a desktop backend is a warning', () => {
    const manifest = (desktop: Record<string, unknown>) => {
      const desktops = [{ id: 'dopame', name: 'Dopame', ...entry, ...desktop }]
      return { apiLevel: API_LEVEL, services: [{ name: 'assistant' }], desktops } as unknown as PackageManifest
    }
    const check = (desktop: Record<string, unknown>) =>
      Manifest.check(manifest(desktop), () => true, () => true, (path) => files.has(path))
    assert.deepEqual(check({ backend: { unit: 'acdes-session-agent@' }, services: [{ name: 'assistant', backend: 'agent' }] }), { errors: [], warnings: [] })
    assert.deepEqual(check({ services: [{ name: 'assistant', backend: 'agent' }] }).warnings, [
      'desktop "dopame": service "assistant" has a backend role, but the desktop has no backend',
    ])
    assert.match(check({ services: [{ name: 'assistant', backend: '' }] }).errors[0]!, /service "assistant": backend is the name of its role/)
    assert.deepEqual(Manifest.desktopServices([{ name: 'assistant', backend: 'agent' }, 'files']), [
      { name: 'assistant', modules: [], backend: 'agent' },
      { name: 'files', modules: [] },
    ])
  })
})

describe('the contract levels a runtime takes', () => {
  test('every level from the lowest supported to the current one, and no other', () => {
    assert.ok(MIN_API_LEVEL >= 1 && MIN_API_LEVEL <= API_LEVEL)
    for (let level = MIN_API_LEVEL; level <= API_LEVEL; level++) {
      assert.equal(Manifest.supports(level), true)
      assert.equal(Manifest.refusal(level), null)
    }
    assert.equal(Manifest.supports(API_LEVEL + 1), false)
    assert.equal(Manifest.supports(MIN_API_LEVEL - 1), false)
    const runtime = MIN_API_LEVEL === API_LEVEL ? `is level ${API_LEVEL}` : `supports levels ${MIN_API_LEVEL}–${API_LEVEL}`
    assert.equal(Manifest.refusal(API_LEVEL + 1), `needs level ${API_LEVEL + 1}, runtime ${runtime}`)
  })
})

describe('shell modules outside a desktop package', () => {
  const app = (id: string) => ({ id, label: 'Store', icon: 'store', entry: '/s/index.html', capabilities: { software: true } })
  const check = (id: string) =>
    Manifest.check({ apiLevel: API_LEVEL, apps: [app(id)], assets: { '/s/': ['web'] } } as unknown as PackageManifest, () => true, () => true, () => true).errors
  test('the community store may declare one, being a system app where acdes trusts its package', () => {
    assert.deepEqual(check('community-store'), [])
  })
  test('any other app is refused', () => {
    assert.ok(check('store').some((e) => e.includes('acde:software is a shell module')))
  })
})

describe('the processes an app may see and signal', () => {
  const check = (processes: unknown) =>
    Manifest.check(
      {
        apiLevel: API_LEVEL,
        apps: [{ id: 'monitor', label: 'Monitor', icon: 'utilities-system-monitor', entry: '/m/index.html', capabilities: { processes } }],
        assets: { '/m/': ['web'] },
      } as unknown as PackageManifest,
      () => true, () => true, () => true,
    ).errors
  test('true reads, {signal: true} also signals, and any other shape is refused', () => {
    assert.deepEqual([check(true), check({ signal: true }), check({ signal: false }), check({})], [[], [], [], []])
    assert.ok(check({ signal: 'yes' }).some((e) => e.includes('processes is true or {"signal": true}')))
    assert.ok(check({ kill: true }).some((e) => e.includes('processes is true or {"signal": true}')))
    assert.deepEqual([Manifest.signals({ processes: { signal: true } }), Manifest.signals({ processes: true }), Manifest.signals({})], [true, false, false])
  })
  test('processes is a capability module that Linux and macOS have', () => {
    const app = Manifest.app({ id: 'monitor', label: 'Monitor', icon: 'utilities-system-monitor', entry: '/index.html', capabilities: { processes: true } })
    assert.equal(typeof app === 'string' ? app : Manifest.importRule('processes', app, { system: false }).allowed, true)
    const lacks = (platform: string) => platformSupport(platform, 'desktop')?.unsupported.includes('processes')
    assert.deepEqual([lacks('linux'), lacks('darwin'), lacks('win32')], [false, false, true])
  })
})

describe('the system information module', () => {
  test('system is a capability module that Linux and macOS have, in a desktop and alone', () => {
    const lacks = (platform: string, mode: 'desktop' | 'standalone') => platformSupport(platform, mode)?.unsupported.includes('system')
    assert.deepEqual([lacks('linux', 'desktop'), lacks('darwin', 'desktop'), lacks('darwin', 'standalone'), lacks('win32', 'desktop')], [false, false, false, true])
  })
})

describe('the network settings module', () => {
  test('network is a capability module that Linux and macOS have, in a desktop and alone', () => {
    const lacks = (platform: string, mode: 'desktop' | 'standalone') => platformSupport(platform, mode)?.unsupported.includes('network')
    assert.deepEqual([lacks('linux', 'desktop'), lacks('darwin', 'desktop'), lacks('darwin', 'standalone'), lacks('win32', 'desktop')], [false, false, false, true])
  })
})

describe('the lifecycle an app declares', () => {
  test('suspendable and endsAnytime are false unless the app says true; anything else is refused', () => {
    assert.deepEqual(Manifest.lifecycle(undefined), { suspendable: false, endsAnytime: false })
    assert.deepEqual(Manifest.lifecycle({ suspendable: true }), { suspendable: true, endsAnytime: false })
    assert.deepEqual(Manifest.lifecycle({ endsAnytime: true }), { suspendable: false, endsAnytime: true })
    assert.equal(Manifest.lifecycle({ suspendable: 'yes' }), 'lifecycle.suspendable is true or false')
    assert.equal(Manifest.lifecycle([]), 'lifecycle is {suspendable?, endsAnytime?}')
    const app = Manifest.app({ id: 'notes', label: 'Notes', icon: 'text-editor', entry: '/index.html', lifecycle: { suspendable: true } })
    assert.deepEqual(typeof app === 'string' ? app : app.lifecycle, { suspendable: true, endsAnytime: false })
    const refused = Manifest.app({ id: 'notes', label: 'Notes', icon: 'text-editor', entry: '/index.html', lifecycle: 1 })
    assert.equal(refused, 'app notes: lifecycle is {suspendable?, endsAnytime?}')
  })
})

describe('the actions an app declares', () => {
  const action = { name: 'add_note', description: 'Add a note', inputSchema: { type: 'object', properties: { text: { type: 'string' } } } }
  const app = (actions: unknown) => Manifest.app({ id: 'notes', label: 'Notes', icon: 'text-editor', entry: '/index.html', actions })

  test('have the shape of a plugin tool, are listed as given, and none by default', () => {
    const listed = app([{ ...action, annotations: { destructive: true, toolRisk: 'risky' }, longRunning: true, target: { type: 'note' } }])
    assert.deepEqual(typeof listed === 'string' ? listed : listed.actions, [
      { ...action, annotations: { destructive: true, toolRisk: 'risky' }, longRunning: true, target: { type: 'note' } },
    ])
    const none = app(undefined)
    assert.deepEqual(typeof none === 'string' ? none : none.actions, [])
  })

  test('a wrong name, a missing or over-long description, a bad schema, bad hints or a second declaration are refused', () => {
    assert.match(String(app([{ ...action, name: 'Add Note' }])), /name is lower case letters/)
    assert.equal(app([{ ...action, description: '' }]), 'app notes: action add_note: needs a description')
    assert.equal(app([{ ...action, description: 'x'.repeat(1025) }]), 'app notes: action add_note: its description is 1025 characters, at most 1024')
    assert.notEqual(typeof app([{ ...action, description: 'x'.repeat(1024) }]), 'string')
    assert.match(String(app([{ ...action, inputSchema: { type: 'string' } }])), /inputSchema is a JSON schema of an object/)
    assert.match(String(app([{ ...action, annotations: { toolRisk: 'scary' } }])), /toolRisk is one of readOnly, risky, destructive/)
    assert.match(String(app([action, action])), /declared twice/)
    assert.match(String(app({})), /actions lists/)
  })
})

describe('the window frame an app asks for', () => {
  const base = { id: 'term', label: 'Terminal', icon: 'utilities-terminal', entry: '/index.html' }
  const app = (frame: unknown) => Manifest.app(frame === undefined ? base : { ...base, frame })
  test('true when left out, false and overlay as given, anything else refused', () => {
    const frames = [undefined, true, false, 'overlay'].map((given) => {
      const read = app(given)
      return typeof read === 'string' ? read : read.frame
    })
    assert.deepEqual(frames, [true, true, false, 'overlay'])
    assert.equal(app('hidden'), "app term: frame is true, false or 'overlay'")
  })
})

describe('the preload module of an app\'s windows', () => {
  const base = { id: 'notes', label: 'Notes', icon: 'text-editor', entry: '/app/notes/index.html' }
  const app = (preload: unknown) => Manifest.app({ ...base, window: { preload } })

  test('is the path of a JavaScript module the package carries, or left out', () => {
    const read = (given: unknown) => {
      const parsed = app(given)
      return typeof parsed === 'string' ? parsed : parsed.window?.preload ?? null
    }
    assert.equal(read(undefined), null)
    assert.equal(read('/app/notes/preload.js'), '/app/notes/preload.js')
    assert.equal(read('/app/notes/preload.mjs'), '/app/notes/preload.mjs')
    for (const bad of ['preload.js', '/app/notes/', '/app/notes/preload.css', '/app/../preload.js', 3]) {
      assert.match(String(read(bad)), /^app notes: window.preload is the path of a JavaScript module/, String(bad))
    }
  })

  test('runs in the page\'s world unless window.world is isolated; anything else is refused', () => {
    const world = (given: unknown) => {
      const parsed = Manifest.app({ ...base, window: { preload: '/app/notes/preload.js', ...(given !== undefined && { world: given }) } })
      return typeof parsed === 'string' ? parsed : parsed.window?.world ?? 'main'
    }
    assert.deepEqual([world(undefined), world('main'), world('isolated')], ['main', 'main', 'isolated'])
    assert.match(String(world('hidden')), /window.world is 'main' \(the default\) or 'isolated'/)
  })

  test('must be in an assets directory', () => {
    const manifest = { apiLevel: API_LEVEL, apps: [{ ...base, window: { preload: '/app/notes/gone.js' } }] } as unknown as PackageManifest
    const found = (url: string) => url !== '/app/notes/gone.js'
    assert.deepEqual(Manifest.check(manifest, () => true, found).errors, ['app "notes": window.preload "/app/notes/gone.js" is in no assets directory'])
  })
})

describe('the fallback document of an app\'s windows', () => {
  const base = { id: 'notes', label: 'Notes', icon: 'text-editor', entry: '/app/notes/index.html' }
  const read = (given: unknown, entry = base.entry) => {
    const parsed = Manifest.app({ ...base, entry, ...(given !== undefined && { fallback: given }), ...(entry.endsWith('/') && { backend: { entry: '/app/notes/backend/server.js' } }) })
    return typeof parsed === 'string' ? parsed : parsed.fallback
  }

  test('is the path of an HTML file the package carries, or left out for the entry', () => {
    assert.equal(read(undefined), null)
    assert.equal(read('/app/notes/index.html'), '/app/notes/index.html')
    assert.equal(read('/app/notes/404.htm'), '/app/notes/404.htm')
    for (const bad of ['404.html', '/app/notes/', '/app/notes/app.js', '/app/../404.html', '/app/notes/404.html?x', 3]) {
      assert.match(String(read(bad)), /^app notes: fallback is the path of an HTML file in the assets/, String(bad))
    }
    assert.match(String(read('/app/notes/404.html', '/')), /fallback is for an HTML entry/)
  })

  test('must be in an assets directory', () => {
    const manifest = { apiLevel: API_LEVEL, apps: [{ ...base, fallback: '/app/notes/gone.html' }] } as unknown as PackageManifest
    const found = (url: string) => url !== '/app/notes/gone.html'
    assert.deepEqual(Manifest.check(manifest, () => true, found).errors, ['app "notes": fallback "/app/notes/gone.html" is in no assets directory'])
  })
})

describe('host paths for an app (fs.paths)', () => {
  const base = { id: 'editor', label: 'Editor', icon: 'text-editor', entry: '/app/editor/index.html' }
  const errors = (app: Record<string, unknown>) =>
    Manifest.check({ apiLevel: API_LEVEL, apps: [{ ...base, ...app }] } as unknown as PackageManifest, () => true, () => true).errors

  test('only an app with a backend may declare it; roots stay optional beside it', () => {
    const backend = { entry: '/app/editor/backend/server.js' }
    assert.deepEqual(errors({ capabilities: { fs: { paths: true } }, backend }), [])
    assert.deepEqual(errors({ capabilities: { fs: { paths: true, roots: ['documents'] } }, backend }), [])
    assert.match(String(errors({ capabilities: { fs: { paths: true } } })), /only an app with a backend/)
    assert.match(String(errors({ capabilities: { fs: { paths: 'yes' } }, backend })), /fs.paths is true or false/)
    const parsed = Manifest.app({ ...base, capabilities: { fs: { paths: true } }, backend })
    assert.equal(typeof parsed === 'object' && Manifest.paths(parsed), true)
    const without = Manifest.app({ ...base, capabilities: { fs: { paths: true } } })
    assert.equal(typeof without === 'object' && Manifest.paths(without), false)
  })
})

describe('an app whose windows open hidden', () => {
  test('window.hidden is true or false; left out, windows open shown', () => {
    const base = { id: 'notes', label: 'Notes', icon: 'text-editor', entry: '/app/notes/index.html' }
    const read = (hidden: unknown) => {
      const parsed = Manifest.app({ ...base, window: { hidden } })
      return typeof parsed === 'string' ? parsed : parsed.window.hidden ?? false
    }
    assert.deepEqual([read(undefined), read(false), read(true)], [false, false, true])
    assert.equal(read('yes'), 'app notes: window.hidden is true or false')
  })
})

test('application backends reject any unknown field', () => {
  const base = { id: 'code', label: 'Code', icon: 'text-editor', entry: '/app/code/index.html' }
  for (const field of ['runtime', 'runtmie']) {
    for (const value of [null, undefined, 'bun', 'node']) {
      assert.match(String(Manifest.app({ ...base, backend: { entry: '/app/code/backend/server.mjs', [field]: value } })), /backend: unknown field/)
    }
  }
  assert.equal(typeof Manifest.app({ ...base, backend: { entry: '/app/code/backend/server.mjs' } }), 'object')
})

describe('the variables an app backend starts with', () => {
  const base = { id: 'code', label: 'Code', icon: 'text-editor', entry: '/app/code/index.html' }
  const read = (env: unknown) => {
    const parsed = Manifest.app({ ...base, backend: { entry: '/app/code/backend/server.js', ...(env !== undefined && { env }) } })
    return typeof parsed === 'string' ? parsed : parsed.backend?.env
  }

  test('names to strings, none when left out; a value may name the app data folder', () => {
    assert.deepEqual(read(undefined), {})
    assert.deepEqual(read({ VSCODE_PORTABLE: '${ACDE_APP_DATA}/portable', MODE: 'a$b' }), { VSCODE_PORTABLE: '${ACDE_APP_DATA}/portable', MODE: 'a$b' })
  })

  test('the launcher\'s own variables, loader and runtime hooks, bad names, non-strings and other ${…} are refused', () => {
    const refused = ['ACDE_APP_DATA', 'acde_x', 'PORT', 'NODE_OPTIONS', 'NODE_PATH', 'node_extra_ca_certs', 'BUN_OPTIONS', 'BUN_CONFIG_X',
      'LD_PRELOAD', 'LD_LIBRARY_PATH', 'DYLD_INSERT_LIBRARIES', 'dyld_library_path', 'Path', 'HOME', 'BASH_ENV', 'ENV']
    for (const name of refused) {
      assert.match(String(read({ [name]: 'x' })), /is not an app's to set/, name)
      assert.ok(Manifest.reservedBackendEnv(name), name)
    }
    for (const name of ['VSCODE_PORTABLE', 'ELECTRON_RUN_AS_NODE', 'MY_NODE', 'XLD_X']) assert.ok(!Manifest.reservedBackendEnv(name), name)
    assert.match(String(read({ '1X': 'x' })), /is not a variable name/)
    assert.match(String(read({ X: 1 })), /must be a string/)
    assert.match(String(read({ X: 'a\0b' })), /without NUL/)
    assert.match(String(read({ X: '${HOME}/x' })), /\$\{HOME\} is not known/)
    assert.match(String(read([])), /backend.env must be an object/)
  })
})

describe('the id of an app', () => {
  const app = (id: string) => Manifest.app({ id, label: 'Notes', icon: 'text-editor', entry: '/index.html' })

  test('is at most 48 bytes, so its socket directory leaves room for socket names', () => {
    assert.equal(typeof app('a'.repeat(48)), 'object')
    const refused = app('a'.repeat(49))
    assert.equal(typeof refused, 'string')
    const reason = /^app a+: the id is 49 bytes, over the limit of 48: the app's Unix sockets live under ACDE_APP/
    assert.match(refused as string, reason)
  })
})
