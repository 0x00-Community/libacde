import { parseColor, type Rgba } from './color'

const BLUR = 0, HUE_ROTATE = 4, DROP_SHADOW = 9

const FILTERS: Record<string, number> = {
  blur: 0, brightness: 1, contrast: 2, grayscale: 3, 'hue-rotate': 4, invert: 5, opacity: 6, saturate: 7, sepia: 8, 'drop-shadow': 9,
}

const AT_MOST_ONE = new Set([FILTERS.grayscale, FILTERS.invert, FILTERS.opacity, FILTERS.sepia])

const TURNS = { deg: 1 / 360, grad: 1 / 400, rad: 1 / (2 * Math.PI), turn: 1 }

export function parseFilter(text: string): number[][] | null {
  let rest = text.trim()
  if (rest.toLowerCase() === 'none') return []
  const out: number[][] = []
  while (rest) {
    const open = /^([a-z-]+)\(/i.exec(rest)
    const kind = open ? FILTERS[open[1]!.toLowerCase()] : undefined
    if (!open || kind === undefined) return null
    const end = closingParen(rest, open[0].length - 1)
    if (end < 0) return null
    const op = filterOp(kind, rest.slice(open[0].length, end).trim())
    if (!op) return null
    out.push(op)
    rest = rest.slice(end + 1).trim()
  }
  return out.length ? out : null
}

function closingParen(text: string, open: number): number {
  let depth = 0
  for (let i = open; i < text.length; i++) {
    if (text[i] === '(') depth++
    else if (text[i] === ')' && --depth === 0) return i
  }
  return -1
}

function filterOp(kind: number, args: string): number[] | null {
  if (kind === DROP_SHADOW) return dropShadow(args)
  if (kind === HUE_ROTATE) return hueRotate(args)
  if (kind === BLUR) {
    const sigma = args ? filterLength(args) : 0
    return sigma === null || sigma < 0 ? null : [BLUR, sigma]
  }
  const amount = args ? filterAmount(args) : 1
  if (amount === null) return null
  return [kind, AT_MOST_ONE.has(kind) ? Math.min(amount, 1) : amount]
}

function filterLength(text: string): number | null {
  const m = /^(-?[\d.]+(?:e-?\d+)?)(px)?$/i.exec(text)
  if (!m || (!m[2] && Number(m[1]) !== 0)) return null
  const v = Number(m[1])
  return Number.isFinite(v) ? v : null
}

function filterAmount(text: string): number | null {
  const m = /^([\d.]+(?:e-?\d+)?)(%)?$/.exec(text)
  if (!m || !Number.isFinite(Number(m[1]))) return null
  return Number(m[1]) / (m[2] ? 100 : 1)
}

function hueRotate(args: string): number[] | null {
  if (!args) return [HUE_ROTATE, 0]
  const m = /^(-?[\d.]+)(deg|grad|rad|turn)?$/i.exec(args)
  if (!m || (!m[2] && Number(m[1]) !== 0)) return null
  const turns = TURNS[(m[2] ?? 'deg').toLowerCase() as keyof typeof TURNS]
  return [HUE_ROTATE, Number(m[1]) * turns * 2 * Math.PI]
}

function dropShadow(args: string): number[] | null {
  const tokens = args.match(/[^\s(]+(?:\([^)]*\))?|\([^)]*\)/g) ?? []
  const lengths: number[] = []
  let rgba: Rgba | null = null
  let closed = false
  for (const token of tokens) {
    const length = filterLength(token)
    if (length !== null) {
      if (closed) return null
      lengths.push(length)
      continue
    }
    if (rgba) return null
    rgba = parseColor(token)
    if (!rgba) return null
    closed = lengths.length > 0
  }
  if (lengths.length < 2 || lengths.length > 3 || (lengths[2] ?? 0) < 0) return null
  return [DROP_SHADOW, lengths[0]!, lengths[1]!, lengths[2] ?? 0, ...(rgba ?? [0, 0, 0, 1])]
}
