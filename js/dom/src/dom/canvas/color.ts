import { canvasRealm } from './surface'

export type Rgba = [number, number, number, number]

const colors = new Map<string, Rgba | null>()

export function parseColor(text: string): Rgba | null {
  let rgba = colors.get(text)
  if (rgba === undefined) {
    const parsed = canvasRealm.parseColor(text)
    rgba = parsed ? [parsed[0]!, parsed[1]!, parsed[2]!, parsed[3]!] : null
    if (colors.size > 1024) colors.clear()
    colors.set(text, rgba)
  }
  return rgba
}
