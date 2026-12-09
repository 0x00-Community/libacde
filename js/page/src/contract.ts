import type { NativeWindow } from '@acde/api'
import type { AppManifest, Capabilities, RunningMode, ShellModule } from '@acde/api/manifest'
import type { CapabilitySnapshot } from './broker/access/capabilities'
import type { Approval } from './broker/access/approval/permissions'
import type { DevRoute } from './dev/routes'
import type { Languages } from './language'
import type { SessionHandoff } from '@acde/dom'

export type { AppManifest, Capabilities }

export interface AppOrigin {
  readonly level: number
  readonly system: boolean
}

export interface WebTier {
  readonly level: number
  readonly system?: boolean
  readonly shell: readonly ShellModule[]
  readonly refused: Readonly<Record<string, string>>
  readonly capabilities?: CapabilitySnapshot
  readonly approvals?: Readonly<Record<string, Approval>>
}

export interface ServiceShape {
  readonly methods: readonly string[]
  readonly values: Readonly<Record<string, unknown>>
  readonly sync: Readonly<Record<string, unknown>>
  readonly callable: boolean
}

export interface WireMenu {
  readonly id: string
  readonly label: string
  readonly items: readonly (WireMenuSeparator | WireMenuItem)[]
}

interface WireMenuSeparator {
  readonly type: 'separator'
}

interface WireMenuItem {
  readonly id: string
  readonly label: string
  readonly shortcut?: string
  readonly checked?: boolean
  readonly disabled?: boolean
  readonly action: boolean
}

export interface StoragePlace {
  readonly key: string
  readonly dir: string | null
  readonly legacy: string | null
}

export interface NativeAccessibility {
  tree(pid: number, title: string | null, limit: number): Promise<string | null>
  act(node: string, action: string, text?: string | null): Promise<boolean>
}

/** The host's navigator facts; without userAgent the page's default user agent applies. An iframe inherits its parent's. */
export interface PageNavigator {
  readonly userAgent?: string
  readonly platform: string
}

export interface PageHost {
  readonly platform: string
  readonly mode: RunningMode
}

/** A window's frame as the page last chose it (acde.window.setFrame), kept by the launcher for the window's next document. */
export interface FrameChoice {
  readonly frame: boolean | 'overlay'
  readonly height: number | null
  readonly shown: 'always' | 'hover' | 'never'
  readonly color: number | null
  readonly symbol: number | null
  readonly position: readonly [number, number] | null
  readonly area: boolean
}

export interface WebInit {
  readonly kind: 'desktop' | 'window'
  readonly name: string
  readonly token: bigint | string
  readonly window: number
  readonly width: number
  readonly height: number
  readonly hidden?: boolean
  readonly scale: number
  readonly screen?: { width: number; height: number; workArea?: { x: number; y: number; width: number; height: number } }
  readonly dark: boolean
  readonly accent?: string | null
  readonly wallTone?: 'light' | 'dark' | null
  readonly glass?: { readonly level: number; readonly reducedTransparency: boolean }
  readonly reducedMotion?: boolean
  readonly titlebar?: number
  readonly frame?: FrameChoice
  readonly languages: Languages
  readonly navigator: PageNavigator
  readonly host: PageHost
  readonly services: Readonly<Record<string, ServiceShape>>
  readonly resources: { prefix: string; dirs: string[] }[]
  readonly page?: string
  readonly standalone?: string | null
  readonly app?: AppManifest
  readonly theme?: string
  readonly request?: Record<string, unknown> | null
  readonly url?: string | null
  readonly history?: SessionHandoff | null
  readonly schemes?: readonly (readonly [string, boolean])[]
  readonly sockets?: string
  readonly channel?: boolean
  readonly backendRoute?: string
  readonly devState?: unknown
  readonly devRoutes?: readonly DevRoute[]
  readonly devInit?: readonly string[]
  readonly tier: WebTier
  readonly windows?: readonly NativeWindow[]
  readonly session?: { readonly own: boolean }
  readonly lock?: boolean
  readonly anchors?: boolean
  readonly opens?: true | 'needs-multiple' | 'not-here'
  readonly port?: { readonly data: unknown }
}

export interface FrameInit {
  readonly kind: 'frame'
  readonly name: string
  readonly width: number
  readonly height: number
  readonly scale: number
  readonly dark: boolean
  readonly resources: { prefix: string; dirs: string[] }[]
  readonly languages: Languages
  readonly navigator: PageNavigator
  readonly url: string
  readonly srcdoc: string | null
  readonly parentOrigin: string
  readonly sandbox: readonly string[] | null
  readonly inFrame?: boolean
}
