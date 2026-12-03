import { DOMException } from '../../core/exception'

const tainted = new WeakSet<object>()
const cleanMedia = new WeakSet<object>()
const placeholders = new WeakMap<object, number>()
const watchers: ((canvas: object) => void)[] = []

export const origins = {
  taint(canvas: object): void {
    if (tainted.has(canvas)) return
    tainted.add(canvas)
    for (const watch of watchers) watch(canvas)
  },
  onTaint(watch: (canvas: object) => void): void {
    watchers.push(watch)
  },
  transferred(canvas: object, placeholder: number): void {
    placeholders.set(canvas, placeholder)
  },
  placeholderOf(canvas: object): number | undefined {
    return placeholders.get(canvas)
  },
  canvasClean(canvas: object): boolean {
    return !tainted.has(canvas)
  },
  mediaOpened(media: object, clean: boolean): void {
    if (clean) cleanMedia.add(media)
    else cleanMedia.delete(media)
  },
  mediaClean(media: object): boolean {
    return cleanMedia.has(media)
  },
  check(canvas: object, message: string): void {
    if (tainted.has(canvas)) throw new DOMException(message, 'SecurityError')
  },
}
