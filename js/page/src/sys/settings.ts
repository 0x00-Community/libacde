import { sys } from './natives'

export interface RuntimeSettings {
  readonly dev: string | null
  readonly debugDir: string | null
  readonly managed: boolean
  readonly packageDirs: readonly string[]
  readonly storage: string | null
  readonly places: string | null
  readonly colorScheme: string | null
  readonly backendRuntime: string | null
  readonly inspectBackend: string | null
}

export const NO_SETTINGS: RuntimeSettings = {
  dev: null, debugDir: null, managed: false, packageDirs: [], storage: null, places: null, colorScheme: null, backendRuntime: null,
  inspectBackend: null,
}

export function settings(): RuntimeSettings {
  return sys().settings()
}
