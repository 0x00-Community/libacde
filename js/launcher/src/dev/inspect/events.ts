import { chordCodes, keyCode } from '../../../../page/src/keys'
import type { InspectInput, PlayEvent, PlayPen } from './types'

export const INPUT_WAIT_MS = 10_000

type At = (e: { x: number; y: number }) => { x: number; y: number }

export function playEvent(event: InspectInput, at: At): PlayEvent {
  switch (event?.type) {
    case 'move':
      return { type: 'move', ...at(event), ...pen(event.pen) }
    case 'down':
    case 'up':
      return { type: event.type, ...at(event), button: button(event.button), ...pen(event.pen) }
    case 'wheel':
      return { type: 'wheel', ...at(event), dx: Number(event.dx) || 0, dy: Number(event.dy) || 0 }
    case 'keydown':
    case 'keyup': {
      const key = String(event.key ?? '')
      const code = keyCode(key) ?? (key.length === 1 ? (chordCodes(key)?.at(-1) ?? null) : null)
      if (code === null) throw new Error(`input: unknown key ${JSON.stringify(event.key)}`)
      return { type: event.type, key, code }
    }
    case 'wait':
      return { type: 'wait', ms: wait(event.ms) }
  }
  const type = JSON.stringify((event as { type?: unknown })?.type)
  throw new Error(`input: an event's type is move, down, up, wheel, keydown, keyup, text or wait, not ${type}`)
}

function pen(given: Partial<PlayPen> | undefined): { pen?: PlayPen } {
  if (given === undefined) return {}
  if (given === null || typeof given !== 'object') throw new Error('input: pen is an object ({pressure, tiltX, tiltY, twist, tangentialPressure, eraser})')
  const number = (name: keyof PlayPen, low: number, high: number) => {
    const value = given[name] ?? 0
    if (typeof value === 'number' && value >= low && value <= high) return value
    throw new Error(`input: pen ${name} is a number from ${low} to ${high}, not ${JSON.stringify(value)}`)
  }
  const read = {
    pressure: number('pressure', 0, 1),
    tangentialPressure: number('tangentialPressure', -1, 1),
    tiltX: number('tiltX', -90, 90),
    tiltY: number('tiltY', -90, 90),
    twist: number('twist', 0, 359),
    eraser: given.eraser === true,
  }
  return { pen: read }
}

function button(name: string | undefined): 'left' | 'right' | 'middle' {
  const chosen = name ?? 'left'
  if (chosen !== 'left' && chosen !== 'right' && chosen !== 'middle') throw new Error(`input: button is left, right or middle, not ${String(name)}`)
  return chosen
}

function wait(given: unknown): number {
  const ms = Number(given)
  if (!(ms >= 0 && ms <= INPUT_WAIT_MS)) throw new Error(`input: wait takes ms from 0 to ${INPUT_WAIT_MS}, not ${JSON.stringify(given)}`)
  return ms
}
