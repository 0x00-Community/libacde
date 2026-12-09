import { userDir } from '../../../page/src/sys/os'
import { join } from '../../../page/src/sys/path'
import { mkdirSync } from './fs'

export function screenshotFile(): string {
  const dir = userDir('PICTURES', 'Pictures')
  mkdirSync(dir, { recursive: true })
  const stamp = new Date().toLocaleString('sv-SE').replace(/:/g, '.')
  return join(dir, `截图 ${stamp}.png`)
}
