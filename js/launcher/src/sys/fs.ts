import { enoent } from '../../../page/src/sys/fs'
import { sys } from './natives'

export function writeFileSync(path: string, data: string | Uint8Array, options?: { mode?: number }): void {
  sys().writeFile(path, data)
  if (options?.mode !== undefined) sys().chmod(path, options.mode)
}

export function mkdirSync(path: string, options?: { recursive?: boolean; mode?: number }): void {
  sys().mkdir(path, options?.recursive ?? false)
  if (options?.mode !== undefined) sys().chmod(path, options.mode)
}

export function renameSync(from: string, to: string): void {
  sys().rename(from, to)
}

export function rmSync(path: string, options?: { recursive?: boolean; force?: boolean }): void {
  if (!options?.force && !sys().exists(path)) throw enoent(path)
  sys().remove(path, options?.recursive ?? false)
}
