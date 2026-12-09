import { DOMException } from '../core/exception'
import { constants, G, illegal, KEY, tag } from '../core/host'
import { NONE, NodeType } from '../native'
import { setAttribute, type Element } from './element'
import { computedStyleOf, metricsOf } from './layout'
import { CONNECTED, dom, idOf, rootElementId, wrap } from './realm'

export type Axis = 'x' | 'y' | 'other'

const NUMBER = /^[+-]?(?:\d+(?:\.\d+)?|\.\d+)(?:[eE][+-]?\d+)?/
const UNIT_TYPES: Record<string, number> = { '': 1, '%': 2, em: 3, ex: 4, px: 5, cm: 6, mm: 7, in: 8, pt: 9, pc: 10 }
const TYPE_UNITS = ['', '', '%', 'em', 'ex', 'px', 'cm', 'mm', 'in', 'pt', 'pc']
const OTHER_UNITS = new Set(['q', 'rem', 'vw', 'vh', 'vmin', 'vmax'])
const ABSOLUTE: Record<string, number> = { '': 1, px: 1, cm: 96 / 2.54, mm: 96 / 25.4, in: 96, pt: 4 / 3, pc: 16, q: 96 / 101.6 }

interface Value {
  readonly number: number
  readonly unit: string
}

export function parseNumber(text: string): number | null {
  const trimmed = text.trim()
  const match = NUMBER.exec(trimmed)
  if (!match || match[0].length !== trimmed.length) return null
  const value = Math.fround(Number(match[0]))
  return Number.isFinite(value) ? value : null
}

function parseLength(text: string): Value | null {
  const trimmed = text.trim()
  const match = NUMBER.exec(trimmed)
  if (!match) return null
  const unit = trimmed.slice(match[0].length).toLowerCase()
  if (!(unit in UNIT_TYPES) && !OTHER_UNITS.has(unit)) return null
  const number = Math.fround(Number(match[0]))
  return Number.isFinite(number) ? { number, unit } : null
}

export function formatNumber(value: number): string {
  if (value === 0) return '0'
  const [mantissa, power] = value.toExponential(5).split('e') as [string, string]
  const exponent = Number(power)
  const trim = (digits: string) => (digits.includes('.') ? digits.replace(/0+$/, '').replace(/\.$/, '') : digits)
  if (exponent < -4 || exponent >= 6) return `${trim(mantissa)}e${exponent < 0 ? '-' : '+'}${String(Math.abs(exponent)).padStart(2, '0')}`
  return trim(value.toFixed(Math.max(0, 5 - exponent)))
}

function serialize(value: Value): string {
  return formatNumber(value.number) + value.unit
}

export function float(value: unknown): number {
  const number = Number(value)
  if (!Number.isFinite(number)) throw new TypeError('The provided float value is non-finite.')
  return Math.fround(number)
}

function svgAncestor(id: number): number {
  const parent = dom.parent(id)
  if (parent === NONE || dom.nodeType(parent) !== NodeType.Element) return NONE
  return dom.closest(parent, 'svg')
}

function viewBoxSize(id: number): [number, number] | null {
  const box = (dom.getAttribute(id, 'viewBox') ?? '').trim().split(/[\s,]+/).map(Number)
  return box.length === 4 && box.every(Number.isFinite) && box[2]! >= 0 && box[3]! >= 0 ? [box[2]!, box[3]!] : null
}

function boxSize(id: number): [number, number] {
  const metrics = metricsOf(id)
  return [metrics?.clientWidth ?? 0, metrics?.clientHeight ?? 0]
}

function viewport(element: Element): [number, number] | null {
  const id = idOf(element)
  const owner = svgAncestor(id)
  if (owner === NONE) return dom.localName(id) === 'svg' ? boxSize(id) : null
  const box = viewBoxSize(owner)
  if (box) return box
  if (svgAncestor(owner) === NONE) return boxSize(owner)
  const svg = wrap<Element>(owner)!
  return [animatedLength(svg, 'width', 'x', '100%').baseVal.value, animatedLength(svg, 'height', 'y', '100%').baseVal.value]
}

function fontSize(id: number): number {
  return parseFloat(computedStyleOf(id, '', 'font-size')) || 16
}

function unresolved(): DOMException {
  return new DOMException('Could not resolve relative length.', 'NotSupportedError')
}

function percentBase(element: Element, axis: Axis): number {
  const size = viewport(element)
  if (!size) return 0
  const [width, height] = size
  return Math.fround(axis === 'x' ? width : axis === 'y' ? height : Math.sqrt((width * width + height * height) / 2))
}

function pixelsPer(unit: string, element: Element): number {
  switch (unit) {
    case 'em':
      return fontSize(idOf(element))
    case 'ex':
      return fontSize(idOf(element)) / 2
    case 'rem':
      return fontSize(rootElementId())
    case 'vw':
      return Number(G.innerWidth) / 100
    case 'vh':
      return Number(G.innerHeight) / 100
    case 'vmin':
      return Math.min(Number(G.innerWidth), Number(G.innerHeight)) / 100
    case 'vmax':
      return Math.max(Number(G.innerWidth), Number(G.innerHeight)) / 100
  }
  throw unresolved()
}

function toPixels({ number, unit }: Value, element: Element | null, axis: Axis): number {
  const absolute = ABSOLUTE[unit]
  if (absolute !== undefined) return Math.fround(number * absolute)
  if (!element?.[CONNECTED]) throw unresolved()
  if (unit === '%') return Math.fround(Math.fround(number * percentBase(element, axis)) / 100)
  return Math.fround(number * pixelsPer(unit, element))
}

function fromPixels(pixels: number, unit: string, element: Element | null, axis: Axis): number {
  const absolute = ABSOLUTE[unit]
  if (absolute !== undefined) return Math.fround(pixels / absolute)
  if (!element?.[CONNECTED]) throw unresolved()
  const base = unit === '%' ? percentBase(element, axis) : pixelsPer(unit, element)
  if (!base) return 0
  return Math.fround(unit === '%' ? Math.fround(pixels * 100) / base : pixels / base)
}

interface Reflected {
  readonly element: Element
  readonly name: string
  readonly axis: Axis
  readonly initial: string
  last: { readonly text: string; readonly value: Value } | null
}

export class SVGLength {
  readonly #reflected: Reflected | null
  readonly #readonly: boolean
  #own: Value = { number: 0, unit: '' }

  constructor(token?: unknown, reflected: Reflected | null = null, readonly = false) {
    illegal(token)
    this.#reflected = reflected
    this.#readonly = readonly
  }

  #read(): Value {
    const reflected = this.#reflected
    if (!reflected) return this.#own
    const text = dom.getAttribute(idOf(reflected.element), reflected.name)
    if (text !== null && text === reflected.last?.text) return reflected.last.value
    return (text !== null && parseLength(text)) || parseLength(reflected.initial)!
  }

  #write(value: Value): void {
    const reflected = this.#reflected
    if (!reflected) {
      this.#own = value
      return
    }
    const text = serialize(value)
    reflected.last = { text, value }
    setAttribute(reflected.element, reflected.name, text)
  }

  #toPixels(value: Value): number {
    return toPixels(value, this.#reflected?.element ?? null, this.#reflected?.axis ?? 'other')
  }

  #fromPixels(pixels: number, unit: string): number {
    return fromPixels(pixels, unit, this.#reflected?.element ?? null, this.#reflected?.axis ?? 'other')
  }

  #checkWritable(): void {
    if (this.#readonly) throw new DOMException('The object is read-only.', 'NoModificationAllowedError')
  }

  get unitType(): number {
    return UNIT_TYPES[this.#read().unit] ?? 0
  }

  get value(): number {
    return this.#toPixels(this.#read())
  }

  set value(value: number) {
    this.#checkWritable()
    const pixels = float(value)
    const { unit } = this.#read()
    this.#write({ number: this.#fromPixels(pixels, unit), unit })
  }

  get valueInSpecifiedUnits(): number {
    return this.#read().number
  }

  set valueInSpecifiedUnits(value: number) {
    this.#checkWritable()
    this.#write({ number: float(value), unit: this.#read().unit })
  }

  get valueAsString(): string {
    return serialize(this.#read())
  }

  set valueAsString(value: string) {
    this.#checkWritable()
    const parsed = parseLength(String(value))
    if (!parsed) throw new DOMException(`The value provided ('${String(value)}') is invalid.`, 'SyntaxError')
    this.#write(parsed)
  }

  newValueSpecifiedUnits(unitType: number, valueInSpecifiedUnits: number): void {
    this.#checkWritable()
    const unit = SVGLength.#unitOf(unitType)
    this.#write({ number: float(valueInSpecifiedUnits), unit })
  }

  convertToSpecifiedUnits(unitType: number): void {
    this.#checkWritable()
    const unit = SVGLength.#unitOf(unitType)
    this.#write({ number: this.#fromPixels(this.value, unit), unit })
  }

  static #unitOf(unitType: unknown): string {
    const type = Number(unitType) & 0xffff
    if (type < 1 || type >= TYPE_UNITS.length) throw new DOMException('Cannot set unit type to an unknown or invalid unit.', 'NotSupportedError')
    return TYPE_UNITS[type]!
  }
}
constants(SVGLength, {
  SVG_LENGTHTYPE_UNKNOWN: 0, SVG_LENGTHTYPE_NUMBER: 1, SVG_LENGTHTYPE_PERCENTAGE: 2, SVG_LENGTHTYPE_EMS: 3, SVG_LENGTHTYPE_EXS: 4,
  SVG_LENGTHTYPE_PX: 5, SVG_LENGTHTYPE_CM: 6, SVG_LENGTHTYPE_MM: 7, SVG_LENGTHTYPE_IN: 8, SVG_LENGTHTYPE_PT: 9, SVG_LENGTHTYPE_PC: 10,
})
tag(SVGLength)

export function createSVGLength(): SVGLength {
  return new SVGLength(KEY)
}

export class SVGAnimatedLength {
  readonly #base: SVGLength
  readonly #anim: SVGLength

  constructor(token?: unknown, reflected?: Reflected) {
    illegal(token)
    this.#base = new SVGLength(KEY, reflected!)
    this.#anim = new SVGLength(KEY, reflected!, true)
  }

  get baseVal(): SVGLength {
    return this.#base
  }

  get animVal(): SVGLength {
    return this.#anim
  }
}
tag(SVGAnimatedLength)

export class SVGAnimatedNumber {
  readonly #element: Element
  readonly #name: string
  readonly #initial: number
  readonly #percent: boolean
  #last: { readonly text: string; readonly value: number } | null = null

  constructor(token?: unknown, element?: Element, name?: string, initial?: number, percent?: boolean) {
    illegal(token)
    this.#element = element!
    this.#name = name!
    this.#initial = initial!
    this.#percent = percent!
  }

  get baseVal(): number {
    const text = dom.getAttribute(idOf(this.#element), this.#name)
    if (text === null) return this.#initial
    if (text === this.#last?.text) return this.#last.value
    const trimmed = text.trim()
    if (this.#percent && trimmed.endsWith('%')) {
      const number = parseNumber(trimmed.slice(0, -1))
      return number === null ? this.#initial : Math.fround(number / 100)
    }
    return parseNumber(trimmed) ?? this.#initial
  }

  set baseVal(value: number) {
    const number = float(value)
    const text = formatNumber(number)
    this.#last = { text, value: number }
    setAttribute(this.#element, this.#name, text)
  }

  get animVal(): number {
    return this.baseVal
  }
}
tag(SVGAnimatedNumber)

const animated = new WeakMap<Element, Map<string, object>>()

function cached<T extends object>(element: Element, name: string, make: () => T): T {
  let own = animated.get(element)
  if (!own) animated.set(element, (own = new Map()))
  let found = own.get(name) as T | undefined
  if (!found) own.set(name, (found = make()))
  return found
}

export function animatedLength(element: Element, name: string, axis: Axis, initial: string): SVGAnimatedLength {
  return cached(element, name, () => new SVGAnimatedLength(KEY, { element, name, axis, initial, last: null }))
}

function accessor(proto: object, name: string, get: (this: Element) => unknown): void {
  Object.defineProperty(proto, name, { get, enumerable: true, configurable: true })
}

export function lengths(cls: { prototype: object }, table: Record<string, readonly [Axis, string?]>): void {
  for (const [name, [axis, initial = '0']] of Object.entries(table)) {
    accessor(cls.prototype, name, function (this: Element) {
      return animatedLength(this, name, axis, initial)
    })
  }
}

export function numbers(cls: { prototype: object }, table: Record<string, readonly [number, boolean?]>): void {
  for (const [name, [initial, percent = false]] of Object.entries(table)) {
    accessor(cls.prototype, name, function (this: Element) {
      return cached(this, name, () => new SVGAnimatedNumber(KEY, this, name, initial, percent))
    })
  }
}

export class SVGAnimatedEnumeration {
  readonly #element: Element
  readonly #name: string
  readonly #values: Readonly<Record<string, number>>
  readonly #initial: number

  constructor(token?: unknown, element?: Element, name?: string, values?: Readonly<Record<string, number>>, initial?: number) {
    illegal(token)
    this.#element = element!
    this.#name = name!
    this.#values = values!
    this.#initial = initial!
  }

  get baseVal(): number {
    const text = dom.getAttribute(idOf(this.#element), this.#name)
    return (text !== null && Object.hasOwn(this.#values, text) ? this.#values[text] : undefined) ?? this.#initial
  }

  set baseVal(value: number) {
    const number = Number(value)
    const wanted = Number.isFinite(number) ? ((Math.trunc(number) % 0x10000) + 0x10000) % 0x10000 : 0
    const keyword = Object.keys(this.#values).find((key) => this.#values[key] === wanted)
    if (wanted === 0 || keyword === undefined) throw new TypeError(`The enumeration value provided (${wanted}) is invalid.`)
    setAttribute(this.#element, this.#name, keyword)
  }

  get animVal(): number {
    return this.baseVal
  }
}
tag(SVGAnimatedEnumeration)

export function enumerations(cls: { prototype: object }, table: Record<string, readonly [Readonly<Record<string, number>>, number]>): void {
  for (const [name, [values, initial]] of Object.entries(table)) {
    accessor(cls.prototype, name, function (this: Element) {
      return cached(this, name, () => new SVGAnimatedEnumeration(KEY, this, name, values, initial))
    })
  }
}
