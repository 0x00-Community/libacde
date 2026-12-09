import type { WireMenu } from '../../../page/src/contract'
import { chordMatches, keyCode } from '../../../page/src/keys'

export function pastesFromMenu(menus: readonly WireMenu[], menu: unknown, item: unknown, mac: boolean): boolean {
  const found = menus.find((m) => m.id === menu)?.items.find((x) => 'id' in x && x.id === item)
  const shortcut = found && 'shortcut' in found ? found.shortcut : undefined
  if (typeof shortcut !== 'string') return false
  const chord = shortcut.toLowerCase()
  if (mac) return chordMatches(chord, keyCode('v')!, { shift: false, ctrl: false, alt: false, meta: true }, true)
  return chordMatches(chord, keyCode('v')!, { shift: false, ctrl: true, alt: false, meta: false }, false)
    || chordMatches(chord, keyCode('insert')!, { shift: true, ctrl: false, alt: false, meta: false }, false)
}
