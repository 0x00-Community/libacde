import type { AppManifest, Capabilities, IconName, ShellModule } from './manifest'

export type AcdeConfig = AppConfig | DesktopConfig

export interface ConfigCommon {
  readonly $schema?: string
  readonly name?: string
  readonly version?: string
  readonly apiLevel?: number
  readonly public?: string
}

export interface WindowAppConfig {
  readonly id?: string
  readonly label?: string
  readonly icon?: IconName
  readonly entry?: string
  /** the HTML file, in the project like `entry`, a window shows at an address of the app that is no file of the app (a single-page
   * app's routes, or a static site's 404 page); the entry when not given */
  readonly fallback?: string
  readonly capabilities?: Capabilities
  readonly optional?: readonly string[]
  readonly services?: readonly string[]
  readonly heapMb?: number
  readonly size?: readonly [number, number]
  readonly multiple?: boolean
  readonly frame?: AppManifest['frame']
  readonly window?: AppManifest['window']
  readonly lifecycle?: AppManifest['lifecycle']
  readonly actions?: AppManifest['actions']
  readonly mimeTypes?: readonly string[]
  readonly backend?: false | BackendConfig
}

export interface BackendConfig {
  readonly entry?: string
  readonly port?: number
  readonly lifetime?: import('./manifest').BackendLifetime
  /** Variables the backend starts with; `${ACDE_APP_DATA}` in a value is the app's data folder. */
  readonly env?: Readonly<Record<string, string>>
  readonly files?: readonly string[]
}

export interface ServiceConfig {
  readonly module: string
  readonly modules?: readonly ShellModule[]
}

export type Framework = 'auto' | 'none' | 'next' | 'nuxt' | 'sveltekit' | 'astro' | 'react-router' | 'remix' | 'angular' | 'vite' | 'cra' | 'script'

export interface AppConfig extends ConfigCommon, WindowAppConfig {
  readonly type: 'app'
  readonly framework?: Framework
}

export interface DesktopConfig extends ConfigCommon {
  readonly type: 'desktop'
  readonly id?: string
  readonly label?: string
  readonly description?: string
  readonly entry?: string
  readonly heapMb?: number
  readonly services?: Readonly<Record<string, string | ServiceConfig>>
  readonly apps?: readonly (WindowAppConfig & { readonly id: string; readonly entry: string })[]
}
