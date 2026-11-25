import { tag } from '../../core/host'
import { DOMMatrix } from '../geometry'

export const COMMANDS = Symbol('commands')

type PathCommand = [string, ...unknown[]]

export class Path2D {
  readonly [COMMANDS]: PathCommand[] = []

  constructor(init?: Path2D | string) {
    if (init instanceof Path2D) this[COMMANDS].push(...init[COMMANDS].map((c) => [...c] as PathCommand))
    else if (typeof init === 'string') this[COMMANDS].push(['svg', init, 1, 0, 0, 1, 0, 0])
  }

  addPath(path: Path2D, transform?: { a?: number; b?: number; c?: number; d?: number; e?: number; f?: number }): void {
    if (!transform) {
      this[COMMANDS].push(...path[COMMANDS])
      return
    }
    const m = DOMMatrix.fromMatrix(transform)
    const p = (x: number, y: number) => [m.a * x + m.c * y + m.e, m.b * x + m.d * y + m.f]
    for (const command of path[COMMANDS]) {
      if (command[0] === 'svg') {
        const [, d, a, b, c, dd, e, f] = command as [string, string, number, number, number, number, number, number]
        const t = m.multiply({ a, b, c, d: dd, e, f })
        this[COMMANDS].push(['svg', d, t.a, t.b, t.c, t.d, t.e, t.f])
        continue
      }
      const [op, ...a] = command as [string, ...number[]]
      if (op === 'moveTo' || op === 'lineTo') this[COMMANDS].push([op, ...p(a[0]!, a[1]!)])
      else if (op === 'quadraticCurveTo') this[COMMANDS].push([op, ...p(a[0]!, a[1]!), ...p(a[2]!, a[3]!)])
      else if (op === 'bezierCurveTo') this[COMMANDS].push([op, ...p(a[0]!, a[1]!), ...p(a[2]!, a[3]!), ...p(a[4]!, a[5]!)])
      else this[COMMANDS].push([op, ...a])
    }
  }

  roundRect(x: number, y: number, w: number, h: number, radii: unknown = 0): void {
    this[COMMANDS].push(['roundRect', x, y, w, h, Array.isArray(radii) ? [...radii] : radii])
  }
}
for (const op of ['closePath', 'moveTo', 'lineTo', 'quadraticCurveTo', 'bezierCurveTo', 'arc', 'arcTo', 'ellipse', 'rect']) {
  Object.defineProperty(Path2D.prototype, op, {
    value(this: Path2D, ...args: unknown[]) {
      this[COMMANDS].push([op, ...args])
    },
    writable: true, enumerable: true, configurable: true,
  })
}
tag(Path2D)
