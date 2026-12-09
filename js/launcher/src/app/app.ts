import { API_LEVEL, Manifest, type AppManifest, type PackageManifest } from '@acde/api/manifest'
import type { DesktopManifest, WallTone } from '@acde/api'
import type { PageHost, WebInit, WebTier } from '../../../page/src/contract'
import type { Languages } from '../../../page/src/language'
import { PageSource } from '../../../page/src/page'
import { stat } from '../sys/fs'
import { sys } from '../sys/natives'
import { isAbsolute, join, normalize } from '../../../page/src/sys/path'
import { resolve } from '../sys/path'

export interface Found {
  readonly dir: string
  readonly app: AppManifest
  readonly resources: { prefix: string; dirs: string[] }[]
}

export interface Files {
  readText(path: string): string | null
  readDir(path: string): string[]
}

function assetPath(path: string): string {
  return (sys().platform === 'win32' ? path.replaceAll('\\', '/') : path).replace(/\/$/, '')
}

function realAssetPath(path: string): string | null {
  try { return assetPath(sys().realpath(path)) }
  catch { return null }
}

function inside(directory: string, root: string): boolean {
  return directory === root || directory.startsWith(`${root}/`)
}

export function assetFile(path: string, resources: readonly { prefix: string; dirs: readonly string[] }[]): string | null {
  let clean: string
  try {
    clean = normalize(decodeURIComponent(path.split(/[?#]/)[0]!))
  } catch {
    return null
  }
  if (!clean.startsWith('/')) return null
  const match = PageSource.longest(clean, resources)
  if (!match) return null
  for (const dir of match.dirs) {
    const file = join(dir, clean.slice(match.prefix.length))
    if (file.startsWith(dir.endsWith('/') ? dir : `${dir}/`) && stat(file)?.isFile) return file
  }
  return null
}

export function appIconFile(found: Found): string | null {
  return Manifest.iconImage(found.app.icon) ? assetFile(found.app.icon, found.resources) : null
}

export interface HostNavigator {
  readonly platform: string
}

export function hostNavigator(platform: string): HostNavigator {
  return { platform: platform === 'darwin' ? 'MacIntel' : platform === 'win32' ? 'Win32' : 'Linux x86_64' }
}

export interface Place {
  readonly width: number
  readonly height: number
  readonly scale: number
  readonly languages: Languages
  readonly navigator: HostNavigator
  readonly host: PageHost
  readonly dark: boolean
  readonly accent: string | null
  readonly wallTone: WallTone
  readonly glass: { readonly level: number; readonly reducedTransparency: boolean }
  readonly reducedMotion: boolean
  readonly titlebar: number
}

export class AppLookup {
  constructor(readonly files: Files) {}

  find(target: string, path: readonly string[], cwd: string): Found {
    const dir = isAbsolute(target) || target.startsWith('.') ? resolve(cwd, target) : null
    if (dir) return this.#first(dir, null) ?? this.#fail(`${dir}: no acde app in its package.json`)
    for (const root of path) {
      const found = this.#first(root, target) ?? this.files.readDir(root).map((name) => this.#first(join(root, name), target)).find(Boolean)
      if (found) return found
    }
    return this.#fail(`no app ${target} in ACDE_PATH (${path.join(':') || 'unset'})`)
  }

  #first(dir: string, id: string | null): Found | null {
    const text = this.files.readText(join(dir, 'package.json'))
    if (text === null) return null
    const manifest = (JSON.parse(text) as { acde?: PackageManifest }).acde
    for (const raw of manifest?.apps ?? []) {
      const app = Manifest.app(raw)
      if (typeof app === 'string') throw new Error(`${dir}/package.json: ${app}`)
      if (id === null || app.id === id) {
        AppLookup.admit(app.id, manifest!)
        return { dir, app, resources: AppLookup.resources(dir, manifest!) }
      }
    }
    return null
  }

  static admit(id: string, manifest: PackageManifest): void {
    const refused = Manifest.levelRefusal(manifest.apiLevel)
    if (refused) throw Object.assign(new Error(`${id}: ${refused}`), { status: 409, code: 'api_level' })
  }

  static resources(dir: string, manifest: PackageManifest): { prefix: string; dirs: string[] }[] {
    const assets = Object.entries((manifest as { assets?: Record<string, unknown> }).assets ?? {})
    const root = realAssetPath(dir)
    const listed = assets
      .filter(([prefix, dirs]) => /^\/(?:[\w.-]+\/)*$/.test(prefix)
        && !prefix.split('/').some((part) => part === '.' || part === '..') && Array.isArray(dirs))
      .map(([prefix, dirs]) => ({ prefix, dirs: AppLookup.#assetDirs(dir, root, dirs as unknown[]) }))
    return listed.some((r) => r.prefix === '/') ? listed : [...listed, { prefix: '/', dirs: [join(dir, '/')] }]
  }

  static #assetDirs(dir: string, root: string | null, dirs: unknown[]): string[] {
    return dirs.filter((d): d is string => typeof d === 'string' && !d.includes('\0') && !isAbsolute(d)
      && !/^[A-Za-z]:/.test(d) && normalize(d).split('/')[0] !== '..')
      .map((d) => join(dir, d, '/'))
      .filter((d) => {
        if (root === null) return true
        const real = realAssetPath(d)
        return real === null || inside(real, root)
      })
  }

  #fail(message: string): never {
    throw Object.assign(new Error(message), { status: 404 })
  }
}

export interface FoundDesktop {
  readonly dir: string
  readonly desktop: DesktopManifest
  readonly resources: { prefix: string; dirs: string[] }[]
}

export class DesktopLookup {
  constructor(readonly files: Files) {}

  static directory(target: string, cwd: string): string | null {
    return isAbsolute(target) || target.startsWith('.') ? resolve(cwd, target) : null
  }

  find(target: string, path: readonly string[], cwd: string): FoundDesktop {
    const dir = DesktopLookup.directory(target, cwd)
    if (dir) return this.#first(dir, null) ?? DesktopLookup.#fail(`${dir}: no acde desktop in its package.json`)
    for (const root of path) {
      const found = this.#first(root, target) ?? this.files.readDir(root).map((name) => this.#first(join(root, name), target)).find(Boolean)
      if (found) return found
    }
    return DesktopLookup.#fail(`no desktop ${target} in ACDE_PATH (${path.join(':') || 'unset'})`)
  }

  #first(dir: string, id: string | null): FoundDesktop | null {
    const text = this.files.readText(join(dir, 'package.json'))
    if (text === null) return null
    const manifest = (JSON.parse(text) as { acde?: PackageManifest }).acde
    const desktop = (manifest?.desktops ?? []).find((d) => id === null || d.id === id)
    if (!desktop) return null
    AppLookup.admit(desktop.id, manifest!)
    return { dir, desktop, resources: AppLookup.resources(dir, manifest!) }
  }

  static #fail(message: string): never {
    throw Object.assign(new Error(message), { status: 404 })
  }
}

export interface Given {
  readonly tier?: WebTier | null
  readonly request?: Record<string, unknown> | null
  readonly services?: WebInit['services']
  /** a page of the app's origin to open at instead of the entry (an app whose entry is an HTML page or server-rendered) */
  readonly path?: string | null
}

function common(token: bigint | string, window: number, place: Place, services: WebInit['services'] = {}) {
  return {
    token,
    window,
    width: place.width * place.scale,
    height: place.height * place.scale,
    scale: place.scale,
    dark: place.dark,
    accent: place.accent,
    wallTone: place.wallTone,
    glass: place.glass,
    reducedMotion: place.reducedMotion,
    titlebar: place.titlebar,
    languages: place.languages,
    navigator: place.navigator,
    host: place.host,
    services,
  }
}

function pageAssets(found: Found): Found['resources'] {
  const backend = (prefix: string) => /^\/app\/[\w-]+\/backend\/$/.test(prefix)
  const canonical = (path: string) => realAssetPath(path) ?? assetPath(path)
  const privateDirs = found.resources.filter((asset) => backend(asset.prefix)).flatMap((asset) => asset.dirs.map(canonical))
  if (!privateDirs.length) return found.resources
  return found.resources.filter((asset) => !backend(asset.prefix)).map(({ prefix, dirs }) => ({
    prefix,
    dirs: dirs.filter((dir) => {
      const actual = canonical(dir)
      return !privateDirs.some((privateDir) => inside(actual, privateDir) || inside(privateDir, actual))
    }),
  }))
}

export function webInit(found: Found, token: bigint | string, place: Place, given: Given = {}, window = 1): WebInit {
  const { app } = found
  const assets = pageAssets(found)
  return {
    kind: 'window',
    name: `${app.id}#${window}`,
    ...common(token, window, place, given.services),
    resources: PageSource.isHtml(app.entry) ? PageSource.rooted(app.entry, assets) : assets,
    app,
    theme: '',
    request: given.request ?? null,
    url: PageSource.isServer(app.entry)
      ? PageSource.ownPage(given.path)
      : PageSource.isHtml(app.entry)
        ? (PageSource.ownPage(given.path) ?? PageSource.pageUrl(app.entry, assets))
        : null,
    tier: given.tier ?? { level: API_LEVEL, shell: [], refused: {} },
  }
}

export function desktopInit(
  page: string, resources: Found['resources'], token: bigint | string, place: Place, tier: WebTier, services: WebInit['services'] = {},
): WebInit {
  return { kind: 'desktop', name: 'desktop', ...common(token, 0, place, services), resources, page, tier }
}
