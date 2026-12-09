import { isAbsolute, normalize, rootOf } from '../../../page/src/sys/path'
import { sys } from './natives'

export function resolve(...parts: string[]): string {
  let path = ''
  for (let i = parts.length - 1; i >= 0 && !isAbsolute(path); i--) path = parts[i] ? `${parts[i]}/${path}` : path
  if (!isAbsolute(path)) path = `${sys().cwd()}/${path}`
  const out = normalize(path)
  return out.length > rootOf(out).length && out.endsWith('/') ? out.slice(0, -1) : out
}
