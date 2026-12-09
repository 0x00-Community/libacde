import { DOMException, guard } from '../core/exception'
import { constants, getters, host, listClass, tag } from '../core/host'
import { setAttribute, type Element } from './element'
import { parseDescriptors, serializeDescriptors } from './descriptors'
import { counterStyleName, counterStyleParts, counterStyleSettable, counterStyleText, identOf, type CounterStyleDescriptor } from './counter-style'
import { env } from './env'
import { computedStyleOf } from './layout'
import { changed, documentId, dom, version, idOf } from './realm'

const INLINE = Symbol('inlineStyle')

const propertyNames = new Map<string, string>()

export function propertyName(key: string): string {
  let name = propertyNames.get(key)
  if (name !== undefined) return name
  if (key.startsWith('--')) name = key
  else if (key === 'cssFloat') name = 'float'
  else if (key.includes('-')) name = key.toLowerCase()
  else {
    const dashed = key.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`)
    name = /^(webkit|moz|ms|o)-/.test(dashed) ? `-${dashed}` : dashed
  }
  if (propertyNames.size > 4096) propertyNames.clear()
  propertyNames.set(key, name)
  return name
}

function propertyKey(name: string): string {
  return name.startsWith('--') ? name : name.toLowerCase()
}

// The property a CSSStyleDeclaration attribute name stands for (cssom-1: the camel-cased
// attribute, the webkit-cased one of a -webkit- property, the dashed one), or null
function attributeProperty(key: string): string | null {
  if (key === 'cssFloat') return 'float'
  if (key.includes('-')) return key.startsWith('--') || key !== key.toLowerCase() ? null : key
  if (!/^[A-Za-z][A-Za-z0-9]*$/.test(key)) return null
  const dashed = key.replace(/[A-Z]/g, (c) => `-${c.toLowerCase()}`)
  // `WebkitBoxOrient` (a leading capital is the property's leading dash), `webkitBoxOrient`
  if (dashed.startsWith('-')) return dashed
  if (dashed.startsWith('webkit-')) return `-${dashed}`
  return dashed
}

const handler: ProxyHandler<CSSStyleDeclaration> = {
  has(target, key) {
    if (typeof key === 'symbol' || Reflect.has(target, key)) return Reflect.has(target, key)
    if (/^\d+$/.test(key)) return Number(key) < target.length
    const name = attributeProperty(key)
    return name !== null && dom.cssPropertySupported(name)
  },
  get(target, key) {
    if (typeof key === 'symbol' || key in target) return Reflect.get(target, key)
    if (/^\d+$/.test(key)) return target.item(Number(key))
    return target.getPropertyValue(propertyName(key))
  },
  set(target, key, value) {
    if (typeof key === 'symbol' || key in target) return Reflect.set(target, key, value)
    target.setProperty(propertyName(key), value === null || value === undefined ? '' : String(value))
    return true
  },
}

interface DeclarationState {
  readonly element: Element | null
  readonly pseudo: string
  readonly computed: boolean
  text: string
  raw: boolean
  textVersion: number
  names: string[] | null
  namesOf: string | number
}

const STATE = Symbol('state')

function sourceOf(style: CSSStyleDeclaration): string {
  const s = style[STATE]
  if (!s.element || s.textVersion === version) return s.text
  s.text = dom.getAttribute(idOf(s.element), 'style') ?? ''
  s.textVersion = version
  return s.text
}

function store(style: CSSStyleDeclaration, text: string): void {
  const s = style[STATE]
  if (s.element && text !== sourceOf(style)) {
    setAttribute(s.element, 'style', text)
    s.textVersion = version
  }
  s.text = text
}

export function inlineDeclaration(style: CSSStyleDeclaration, name: string): { value: string; important: boolean } | null {
  const text = sourceOf(style)
  const value = dom.styleGet(text, name)
  return value === '' ? null : { value, important: dom.stylePriority(text, name) }
}

export function editInline(style: CSSStyleDeclaration, edits: Iterable<readonly [name: string, value: string, important: boolean]>): void {
  const element = style[STATE].element
  if (element) {
    const flat: string[] = []
    for (const [name, value, important] of edits) flat.push(name, value, important ? '1' : '0')
    const text = flat.length ? dom.inlineStyleEdit(idOf(element), flat) : null
    if (text !== null) store(style, text)
    return
  }
  const before = sourceOf(style)
  let text = before
  for (const [name, value, important] of edits) text = dom.styleSet(text, name, value, important ? 1 : 0) ?? text
  if (text !== before) store(style, text)
}

function rawEdit(style: CSSStyleDeclaration, name: string, value: string, important: boolean): void {
  const descriptors = parseDescriptors(style[STATE].text)
  if (value.trim() === '') descriptors.delete(name)
  else descriptors.set(name, { value: value.trim(), important })
  style[STATE].text = serializeDescriptors(descriptors)
}

function writable(style: CSSStyleDeclaration): void {
  if (style[STATE].computed) throw new DOMException("Failed to execute 'setProperty' on 'CSSStyleDeclaration': These styles are computed, and therefore read-only.", 'NoModificationAllowedError')
}

function nameList(style: CSSStyleDeclaration): string[] {
  const s = style[STATE]
  const key = s.computed ? version : sourceOf(style)
  if (s.names && s.namesOf === key) return s.names
  if (s.computed) {
    const all = dom.computedStyleAll(idOf(s.element!), s.pseudo)
    const names: string[] = []
    for (let i = 0; i < all.length; i += 2) names.push(all[i]!)
    s.names = names
  } else {
    s.names = s.raw ? [...parseDescriptors(key as string).keys()] : dom.styleNames(key as string)
  }
  s.namesOf = key
  return s.names
}

export class CSSStyleDeclaration {
  readonly [STATE]: DeclarationState

  constructor(element: Element | null = null, computed = false, pseudo = '') {
    this[STATE] = { element, pseudo, computed, text: '', raw: false, textVersion: -1, names: null, namesOf: -1 }
  }

  get cssText(): string {
    if (this[STATE].computed) return ''
    if (this[STATE].raw) return serializeDescriptors(parseDescriptors(this[STATE].text))
    return dom.styleText(sourceOf(this))
  }
  set cssText(text: string) {
    writable(this)
    const s = this[STATE]
    if (s.raw) {
      s.text = serializeDescriptors(parseDescriptors(String(text)))
      return
    }
    const serialized = (s.element && dom.inlineStyleText(idOf(s.element), String(text))) ?? dom.styleText(String(text))
    if (s.element) {
      setAttribute(s.element, 'style', serialized)
      s.textVersion = version
    }
    s.text = serialized
  }

  get length(): number {
    return nameList(this).length
  }

  item(index: number): string {
    return nameList(this)[index] ?? ''
  }

  getPropertyValue(name: string): string {
    const key = propertyKey(String(name))
    const s = this[STATE]
    if (s.computed) return computedStyleOf(idOf(s.element!), s.pseudo, key)
    if (s.raw) return parseDescriptors(s.text).get(key)?.value ?? ''
    return dom.styleGet(sourceOf(this), key)
  }

  getPropertyPriority(name: string): string {
    if (this[STATE].computed) return ''
    if (this[STATE].raw) return parseDescriptors(this[STATE].text).get(propertyKey(String(name)))?.important ? 'important' : ''
    return dom.stylePriority(sourceOf(this), propertyKey(String(name))) ? 'important' : ''
  }

  setProperty(name: string, value: string | null, priority = ''): void {
    writable(this)
    const text = value === null || value === undefined ? '' : String(value)
    const important = String(priority).toLowerCase() === 'important'
    if (priority && !important && text !== '') return
    if (this[STATE].raw) return rawEdit(this, propertyKey(String(name)), text, important)
    editInline(this, [[propertyKey(String(name)), text, important]])
  }

  removeProperty(name: string): string {
    writable(this)
    const key = propertyKey(String(name))
    const old = this.getPropertyValue(key)
    if (this[STATE].raw) rawEdit(this, key, '', false)
    else editInline(this, [[key, '', false]])
    return old
  }

  get cssFloat(): string {
    return this.getPropertyValue('float')
  }
  set cssFloat(value: string) {
    this.setProperty('float', value)
  }

  *[Symbol.iterator](): IterableIterator<string> {
    yield* nameList(this)
  }
}
getters(CSSStyleDeclaration.prototype, { parentRule: null })
tag(CSSStyleDeclaration)

export function inlineStyle(element: Element): CSSStyleDeclaration {
  const holder = element as unknown as { [INLINE]?: CSSStyleDeclaration }
  return (holder[INLINE] ??= new Proxy(new CSSStyleDeclaration(element), handler))
}

export function computedStyle(element: Element, pseudo: string): CSSStyleDeclaration {
  return new Proxy(new CSSStyleDeclaration(element, true, pseudo), handler)
}

function freeStyle(text: string, raw = false): CSSStyleDeclaration {
  const style = new CSSStyleDeclaration(null)
  style[STATE].text = text
  style[STATE].raw = raw
  return new Proxy(style, handler)
}

const TEXT = Symbol('text')
const DETACH = Symbol('detach')
const COUNT = Symbol('count')
const AT = Symbol('at')

interface RuleOwner {
  [COUNT](): number
  [AT](index: number): CSSRule
}

class RuleCache {
  objects: (CSSRule | undefined)[] = []

  at(index: number, text: string, make: () => CSSRule): CSSRule {
    const held = this.objects[index]
    if (held && held[TEXT] === text) return held
    const made = make()
    this.objects[index] = made
    return made
  }

  insert(index: number): void {
    this.objects.splice(index, 0, undefined)
  }

  remove(index: number): void {
    this.objects.splice(index, 1)[0]?.[DETACH]()
  }

  clear(): void {
    for (const rule of this.objects.splice(0)) rule?.[DETACH]()
  }
}

export class CSSRule {
  [TEXT]: string
  #sheet: CSSStyleSheet | null
  #parent: CSSGroupingRule | null

  constructor(text: string, sheet: CSSStyleSheet | null, parent: CSSGroupingRule | null = null) {
    this[TEXT] = text
    this.#sheet = sheet
    this.#parent = parent
  }
  get cssText(): string {
    return this[TEXT]
  }
  get parentStyleSheet(): CSSStyleSheet | null {
    return this.#sheet
  }
  get parentRule(): CSSGroupingRule | null {
    return this.#parent
  }
  get type(): number {
    const text = this[TEXT].trimStart()
    if (text.startsWith('@media')) return 4
    if (text.startsWith('@font-face')) return 5
    if (text.startsWith('@keyframes')) return 7
    if (text.startsWith('@import')) return 3
    if (text.startsWith('@supports')) return 12
    if (text.startsWith('@counter-style')) return 11
    return text.startsWith('@') ? 0 : 1
  }
  get selectorText(): string {
    return this.type === 1 ? this[TEXT].slice(0, this[TEXT].indexOf('{')).trim() : ''
  }
  get style(): CSSStyleDeclaration {
    const open = this[TEXT].indexOf('{')
    const text = this[TEXT].trimStart()
    const descriptors = text.startsWith('@') && !/^@position-try\b/i.test(text)
    return freeStyle(open < 0 ? '' : this[TEXT].slice(open + 1, this[TEXT].lastIndexOf('}')), descriptors)
  }
  [DETACH](): void {
    this.#sheet = null
    this.#parent = null
  }
}
constants(CSSRule, { STYLE_RULE: 1, IMPORT_RULE: 3, MEDIA_RULE: 4, FONT_FACE_RULE: 5, KEYFRAMES_RULE: 7, COUNTER_STYLE_RULE: 11, SUPPORTS_RULE: 12 })
tag(CSSRule)
export class CSSStyleRule extends CSSRule {}
tag(CSSStyleRule)

function parts(text: string): { prelude: string; inner: string[] } {
  const open = text.indexOf('{'), close = text.lastIndexOf('}')
  if (open < 0 || close <= open) return { prelude: text.trim(), inner: [] }
  return { prelude: text.slice(0, open).trim(), inner: splitRules(text.slice(open + 1, close)) }
}

function joined(prelude: string, inner: readonly string[]): string {
  return inner.length === 0 ? `${prelude} {\n}` : `${prelude} {\n${inner.map((rule) => `  ${rule}`).join('\n')}\n}`
}

let rewrite: (rule: CSSRule, text: string) => void

export class CSSGroupingRule extends CSSRule implements RuleOwner {
  readonly #cache = new RuleCache()
  #list: CSSRuleList | null = null

  get cssRules(): CSSRuleList {
    return (this.#list ??= new Proxy(new CSSRuleList(this), ruleIndex))
  }

  [COUNT](): number {
    return parts(this[TEXT]).inner.length
  }

  [AT](index: number): CSSRule {
    const text = parts(this[TEXT]).inner[index] ?? ''
    return this.#cache.at(index, text, () => ruleOf(text, this.parentStyleSheet, this))
  }

  insertRule(rule: string, index = 0): number {
    const what = `Failed to execute 'insertRule' on '${this[Symbol.toStringTag as never] ?? 'CSSGroupingRule'}'`
    const text = String(rule).trim()
    const at = Number(index) >>> 0
    const { prelude, inner } = parts(this[TEXT])
    if (!text || splitRules(text).length !== 1) throw new DOMException(`${what}: Failed to parse the rule '${rule}'.`, 'SyntaxError')
    if (at > inner.length) throw new DOMException(`${what}: The index provided (${index}) is larger than the maximum index (${inner.length}).`, 'IndexSizeError')
    const before = this[TEXT]
    inner.splice(at, 0, text)
    rewrite(this, joined(prelude, inner))
    if (parts(this[TEXT]).inner.length !== inner.length) {
      rewrite(this, before)
      throw new DOMException(`${what}: Failed to parse the rule '${rule}'.`, 'SyntaxError')
    }
    this.#cache.insert(at)
    return at
  }

  deleteRule(index: number): void {
    const what = `Failed to execute 'deleteRule' on '${this[Symbol.toStringTag as never] ?? 'CSSGroupingRule'}'`
    const at = Number(index) >>> 0
    const { prelude, inner } = parts(this[TEXT])
    if (at >= inner.length) throw new DOMException(`${what}: The index provided (${index}) is larger than the maximum index (${inner.length - 1}).`, 'IndexSizeError')
    inner.splice(at, 1)
    rewrite(this, joined(prelude, inner))
    this.#cache.remove(at)
  }
}
tag(CSSGroupingRule)

export class CSSConditionRule extends CSSGroupingRule {
  get conditionText(): string {
    return parts(this[TEXT]).prelude.replace(/^@(media|supports)\b/i, '').trim()
  }
}
tag(CSSConditionRule)

export class CSSMediaRule extends CSSConditionRule {
  get media(): { mediaText: string; length: number } {
    const text = this.conditionText
    return { mediaText: text, length: text ? text.split(',').length : 0 }
  }
}
tag(CSSMediaRule)

export class CSSSupportsRule extends CSSConditionRule {}
tag(CSSSupportsRule)

export class CSSCounterStyleRule extends CSSRule {
  get name(): string {
    const prelude = counterStyleParts(this[TEXT]).prelude.replace(/^@counter-style/i, '')
    return identOf(prelude) ?? prelude.trim()
  }
  set name(value: string) {
    const name = counterStyleName(String(value))
    if (name === null) return
    rewrite(this, counterStyleText(CSS.escape(name), counterStyleParts(this[TEXT]).descriptors))
  }
  get system(): string {
    return this.#get('system')
  }
  set system(value: string) {
    this.#set('system', value)
  }
  get symbols(): string {
    return this.#get('symbols')
  }
  set symbols(value: string) {
    this.#set('symbols', value)
  }
  get additiveSymbols(): string {
    return this.#get('additive-symbols')
  }
  set additiveSymbols(value: string) {
    this.#set('additive-symbols', value)
  }
  get negative(): string {
    return this.#get('negative')
  }
  set negative(value: string) {
    this.#set('negative', value)
  }
  get prefix(): string {
    return this.#get('prefix')
  }
  set prefix(value: string) {
    this.#set('prefix', value)
  }
  get suffix(): string {
    return this.#get('suffix')
  }
  set suffix(value: string) {
    this.#set('suffix', value)
  }
  get range(): string {
    return this.#get('range')
  }
  set range(value: string) {
    this.#set('range', value)
  }
  get pad(): string {
    return this.#get('pad')
  }
  set pad(value: string) {
    this.#set('pad', value)
  }
  get speakAs(): string {
    return this.#get('speak-as')
  }
  set speakAs(value: string) {
    this.#set('speak-as', value)
  }
  get fallback(): string {
    return this.#get('fallback')
  }
  set fallback(value: string) {
    this.#set('fallback', value)
  }

  #get(name: CounterStyleDescriptor): string {
    return counterStyleParts(this[TEXT]).descriptors.get(name) ?? ''
  }

  #set(name: CounterStyleDescriptor, value: string): void {
    const text = String(value)
    const before = this[TEXT]
    const descriptors = counterStyleParts(before).descriptors
    if (!counterStyleSettable(descriptors, name, text)) return
    descriptors.set(name, text)
    rewrite(this, counterStyleText(CSS.escape(this.name), descriptors))
    if (!counterStyleParts(this[TEXT]).descriptors.has(name)) rewrite(this, before)
  }
}
tag(CSSCounterStyleRule)

function splitRules(text: string): string[] {
  const rules: string[] = []
  let depth = 0, start = 0, quote = ''
  for (let i = 0; i < text.length; i++) {
    const c = text[i]!
    if (quote) {
      if (c === '\\') i++
      else if (c === quote) quote = ''
      continue
    }
    if (c === '/' && text[i + 1] === '*') {
      const end = text.indexOf('*/', i + 2)
      i = end < 0 ? text.length : end + 1
      continue
    }
    if (c === '"' || c === "'") quote = c
    else if (c === '{') depth++
    else if (c === '}') {
      depth--
      if (depth === 0) {
        rules.push(text.slice(start, i + 1).trim())
        start = i + 1
      }
    } else if (c === ';' && depth === 0) {
      const rule = text.slice(start, i + 1).trim()
      if (rule) rules.push(rule)
      start = i + 1
    }
  }
  return rules.filter(Boolean)
}

const SHEET = Symbol('sheet')

export class CSSRuleList {
  readonly [SHEET]: RuleOwner

  constructor(owner: RuleOwner) {
    this[SHEET] = owner
  }

  get length(): number {
    return this[SHEET][COUNT]()
  }

  item(index: number): CSSRule | null {
    const i = Number(index) >>> 0
    return i < this[SHEET][COUNT]() ? this[SHEET][AT](i) : null
  }

  *[Symbol.iterator](): IterableIterator<CSSRule> {
    const n = this.length
    for (let i = 0; i < n; i++) yield this[SHEET][AT](i)
  }
}
tag(CSSRuleList)

const ruleIndex: ProxyHandler<CSSRuleList> = {
  get(target, key) {
    if (typeof key === 'string' && key.length > 0 && key.charCodeAt(0) >= 48 && key.charCodeAt(0) <= 57 && String(Number(key)) === key) return target.item(Number(key)) ?? undefined
    return Reflect.get(target, key)
  },
  has(target, key) {
    if (typeof key === 'string' && key.length > 0 && key.charCodeAt(0) >= 48 && key.charCodeAt(0) <= 57 && String(Number(key)) === key) return Number(key) < target.length
    return Reflect.has(target, key)
  },
}

const NO_SERIAL = -2

let ruleCount: (sheet: CSSStyleSheet) => number
export let fontFaceTexts: (sheet: CSSStyleSheet) => string[]
export let adoptable: (value: unknown, document: number, what: string) => CSSStyleSheet
export let sheetKey: (sheet: CSSStyleSheet) => number

let keys = 0
const droppedSheets = new FinalizationRegistry<number>((key) => dom.dropConstructedSheet(key))

function withoutImports(rules: string[]): string[] {
  return rules.filter((rule) => !/^@import\b/i.test(rule))
}

function ruleOf(text: string, sheet: CSSStyleSheet | null, parent: CSSGroupingRule | null): CSSRule {
  const start = text.trimStart()
  if (/^@media\b/i.test(start)) return new CSSMediaRule(text, sheet, parent)
  if (/^@supports\b/i.test(start)) return new CSSSupportsRule(text, sheet, parent)
  if (/^@counter-style\b/i.test(start)) return new CSSCounterStyleRule(text, sheet, parent)
  return start.startsWith('@') ? new CSSRule(text, sheet, parent) : new CSSStyleRule(text, sheet, parent)
}

export class CSSStyleSheet implements RuleOwner {
  #rules: string[] = []
  readonly #cache = new RuleCache()
  readonly #owner: Element | null
  readonly #serial: number = NO_SERIAL
  readonly #href: string | null = null
  readonly #opaque: boolean = false
  readonly #document: number = -1
  readonly #mediaText: string = ''
  readonly #baseUrl: string | null = null
  #list: CSSRuleList | null = null
  #disabled = false
  #key = 0

  constructor(options?: { media?: string | { mediaText: string }; disabled?: boolean; baseURL?: string }, owner: Element | null = null) {
    this.#owner = owner
    if (!owner) {
      const media = options?.media
      const baseURL = options?.baseURL
      this.#disabled = !!options?.disabled
      this.#document = documentId
      this.#mediaText = media !== null && typeof media === 'object' ? String(media.mediaText) : String(media ?? '')
      this.#baseUrl = baseURL === undefined ? env.url : (host.parseUrl(String(baseURL), env.url)?.href ?? null)
      if (this.#baseUrl === null) throw new DOMException(`Failed to construct 'CSSStyleSheet': The base URL '${baseURL}' is not valid.`, 'NotAllowedError')
      return
    }
    if (dom.localName(idOf(owner)) !== 'link') return
    this.#serial = dom.sheetSerial(idOf(owner))
    this.#href = dom.sheetUrl(idOf(owner))
    this.#opaque = dom.sheetOpaque(idOf(owner))
  }

  get disabled(): boolean {
    return this.#owner ? dom.sheetDisabled(idOf(this.#owner)) : this.#disabled
  }
  set disabled(value: boolean) {
    if (!this.#owner) {
      this.#disabled = !!value
      this.#adopted()
      return
    }
    dom.setSheetDisabled(idOf(this.#owner), !!value)
    changed()
  }

  get ownerNode(): Element | null {
    return this.#owner
  }
  get href(): string | null {
    return this.#href
  }
  get media(): { mediaText: string; length: number } {
    const text = (this.#owner ? dom.getAttribute(idOf(this.#owner), 'media') : this.#mediaText) ?? ''
    return { mediaText: text, length: text.trim() ? text.split(',').length : 0 }
  }

  #open(access: string): void {
    if (this.#opaque) throw new DOMException(access, 'SecurityError')
  }

  #constructed(member: string): void {
    if (this.#owner) throw new DOMException(`Failed to execute '${member}' on 'CSSStyleSheet': Can't call ${member} on non-constructed CSSStyleSheets.`, 'NotAllowedError')
  }

  #native(): number {
    if (!this.#owner) return -1
    if (this.#serial !== NO_SERIAL && (this.#opaque || dom.sheetSerial(idOf(this.#owner)) !== this.#serial)) return -1
    return dom.sheetRuleCount(idOf(this.#owner))
  }

  #text(): string[] {
    if (this.#owner && this.#serial === NO_SERIAL) this.#rules = splitRules(dom.textContent(idOf(this.#owner)))
    return this.#rules
  }

  static {
    ruleCount = (sheet) => {
      const n = sheet.#native()
      return n >= 0 ? n : sheet.#text().length
    }
    rewrite = (rule, text) => {
      const parent = rule.parentRule
      if (parent) {
        const { prelude, inner } = parts(parent[TEXT])
        const at = Array.from({ length: inner.length }, (_, i) => i).find((i) => parent[AT](i) === rule)
        if (at === undefined) return void (rule[TEXT] = text)
        inner[at] = text
        rewrite(parent, joined(prelude, inner))
        rule[TEXT] = parts(parent[TEXT]).inner[at] ?? text
        return
      }
      const sheet = rule.parentStyleSheet
      const at = sheet ? sheet.#cache.objects.indexOf(rule) : -1
      const current = sheet && at >= 0 ? (sheet.#native() >= 0 ? dom.sheetRule(idOf(sheet.#owner!), at) : sheet.#text()[at]) : undefined
      if (!sheet || current !== rule[TEXT]) return void (rule[TEXT] = text)
      if (sheet.#native() >= 0) {
        const owner = idOf(sheet.#owner!)
        guard(() => {
          dom.sheetDeleteRule(owner, at)
          dom.sheetInsertRule(owner, text, at)
        })
        changed()
        rule[TEXT] = dom.sheetRule(owner, at)
        return
      }
      sheet.#text()[at] = text
      sheet.#flush()
      rule[TEXT] = text
    }
    adoptable = (value, document, what) => {
      if (!(value instanceof CSSStyleSheet)) {
        const tag = value !== null && typeof value === 'object' ? Object.prototype.toString.call(value) : ''
        if (tag === '[object CSSStyleSheet]') throw new DOMException(`${what}: Sharing constructed stylesheets in multiple documents is not allowed`, 'NotAllowedError')
        throw new TypeError(`${what}: Failed to convert value to 'CSSStyleSheet'.`)
      }
      if (value.#owner) throw new DOMException(`${what}: Can't adopt non-constructed stylesheets.`, 'NotAllowedError')
      if (value.#document !== document) throw new DOMException(`${what}: Sharing constructed stylesheets in multiple documents is not allowed`, 'NotAllowedError')
      return value
    }
    sheetKey = (sheet) => {
      if (sheet.#key) return sheet.#key
      sheet.#key = ++keys
      droppedSheets.register(sheet, sheet.#key)
      sheet.#adopted()
      return sheet.#key
    }
    fontFaceTexts = (sheet) => {
      const owner = sheet.#owner
      const live = owner !== null && sheet.#serial !== NO_SERIAL && dom.sheetSerial(idOf(owner)) === sheet.#serial
      return live ? dom.sheetFontFaces(idOf(owner)) : sheet.#text().filter((text) => /^\s*@font-face\b/i.test(text))
    }
  }

  [COUNT](): number {
    return ruleCount(this)
  }

  [AT](index: number): CSSRule {
    const text = this.#native() >= 0 ? dom.sheetRule(idOf(this.#owner!), index) : (this.#text()[index] ?? '')
    return this.#cache.at(index, text, () => ruleOf(text, this, null))
  }

  get cssRules(): CSSRuleList {
    this.#open("Failed to read the 'cssRules' property from 'CSSStyleSheet': Cannot access rules")
    return (this.#list ??= new Proxy(new CSSRuleList(this), ruleIndex))
  }

  get rules(): CSSRuleList {
    this.#open("Failed to read the 'rules' property from 'CSSStyleSheet': Cannot access rules")
    return (this.#list ??= new Proxy(new CSSRuleList(this), ruleIndex))
  }

  insertRule(rule: string, index = 0): number {
    this.#open("Failed to execute 'insertRule' on 'CSSStyleSheet': Cannot access StyleSheet to insertRule")
    const text = String(rule)
    const at = Number(index) >>> 0
    if (this.#native() >= 0) {
      const inserted = guard(() => dom.sheetInsertRule(idOf(this.#owner!), text, at))
      changed()
      this.#cache.insert(inserted)
      return inserted
    }
    const rules = this.#text()
    const trimmed = text.trim()
    if (!trimmed || splitRules(trimmed).length !== 1) throw new DOMException(`Failed to execute 'insertRule' on 'CSSStyleSheet': Failed to parse the rule '${rule}'.`, 'SyntaxError')
    if (!this.#owner && withoutImports([trimmed]).length === 0) throw new DOMException(`Failed to execute 'insertRule' on 'CSSStyleSheet': Can't insert @import rules into a constructed stylesheet.`, 'SyntaxError')
    if (at > rules.length) throw new DOMException(`Failed to execute 'insertRule' on 'CSSStyleSheet': The index provided (${index}) is larger than the maximum index (${rules.length}).`, 'IndexSizeError')
    rules.splice(at, 0, trimmed)
    this.#flush()
    this.#cache.insert(at)
    return at
  }

  addRule(selector: string, style: string, index?: number): number {
    this.insertRule(`${selector} { ${style} }`, index ?? ruleCount(this))
    return -1
  }

  deleteRule(index: number): void {
    this.#open("Failed to execute 'deleteRule' on 'CSSStyleSheet': Cannot access StyleSheet to deleteRule")
    const at = Number(index) >>> 0
    if (this.#native() >= 0) {
      guard(() => dom.sheetDeleteRule(idOf(this.#owner!), at))
      changed()
      this.#cache.remove(at)
      return
    }
    const rules = this.#text()
    if (at >= rules.length) throw new DOMException(`Failed to execute 'deleteRule' on 'CSSStyleSheet': The index provided (${index}) is larger than the maximum index (${rules.length - 1}).`, 'IndexSizeError')
    rules.splice(at, 1)
    this.#flush()
    this.#cache.remove(at)
  }

  removeRule(index = 0): void {
    this.deleteRule(index)
  }

  replaceSync(text: string): void {
    this.#constructed('replaceSync')
    this.#rules = withoutImports(splitRules(String(text)))
    this.#cache.clear()
    this.#adopted()
  }

  async replace(text: string): Promise<CSSStyleSheet> {
    this.#constructed('replace')
    this.#rules = withoutImports(splitRules(String(text)))
    this.#cache.clear()
    this.#adopted()
    return this
  }

  #flush(): void {
    if (!this.#owner) return this.#adopted()
    if (this.#serial === NO_SERIAL) (this.#owner as unknown as { textContent: string }).textContent = this.#rules.join('\n')
  }

  #adopted(): void {
    if (!this.#key) return
    dom.constructedSheet(this.#key, this.#rules.join('\n'), this.#mediaText, this.#disabled, this.#baseUrl)
    changed()
  }
}
getters(CSSStyleSheet.prototype, { type: 'text/css', title: null, parentStyleSheet: null, ownerRule: null })
tag(CSSStyleSheet)

export const StyleSheetList = listClass<CSSStyleSheet>('StyleSheetList')
export type StyleSheetList = InstanceType<typeof StyleSheetList>

export const CSS = {
  escape(value: string): string {
    const text = String(value)
    let out = ''
    for (let i = 0; i < text.length; i++) {
      const c = text.charCodeAt(i)
      if (c === 0) out += '�'
      else if ((c >= 1 && c <= 31) || c === 127 || (i === 0 && c >= 48 && c <= 57) || (i === 1 && c >= 48 && c <= 57 && text.charCodeAt(0) === 45)) out += `\\${c.toString(16)} `
      else if (i === 0 && c === 45 && text.length === 1) out += `\\${text[i]}`
      else if (c >= 128 || c === 45 || c === 95 || (c >= 48 && c <= 57) || (c >= 65 && c <= 90) || (c >= 97 && c <= 122)) out += text[i]
      else out += `\\${text[i]}`
    }
    return out
  },
  supports(...args: readonly unknown[]): boolean {
    if (args.length === 0) throw new TypeError("Failed to execute 'supports' on 'CSS': 1 argument required, but only 0 present.")
    if (args.length === 1) return dom.cssSupports(String(args[0]))
    return dom.cssSupportsDeclaration(String(args[0]), String(args[1]))
  },
  registerProperty(...args: readonly unknown[]): void {
    const what = "Failed to execute 'registerProperty' on 'CSS'"
    if (args.length === 0) throw new TypeError(`${what}: 1 argument required, but only 0 present.`)
    const definition = args[0]
    if (definition === null || (typeof definition !== 'object' && typeof definition !== 'function')) {
      throw new TypeError(`${what}: The provided value is not of type 'PropertyDefinition'.`)
    }
    const members = definition as Record<string, unknown>
    const inherits = members['inherits']
    if (inherits === undefined) throw new TypeError(`${what}: Failed to read the 'inherits' property from 'PropertyDefinition': Required member is undefined.`)
    const initialValue = members['initialValue']
    const initial = initialValue === undefined ? null : String(initialValue)
    const nameValue = members['name']
    if (nameValue === undefined) throw new TypeError(`${what}: Failed to read the 'name' property from 'PropertyDefinition': Required member is undefined.`)
    const name = String(nameValue)
    const syntaxValue = members['syntax']
    const syntax = syntaxValue === undefined ? '*' : String(syntaxValue)
    const outcome = dom.cssRegisterProperty(name, syntax, inherits ? 1 : 0, initial === null ? 0 : 1, initial ?? '')
    if (outcome === 1) throw new DOMException(`${what}: The name, syntax or initial value of '${name}' is not valid.`, 'SyntaxError')
    if (outcome === 2) throw new DOMException(`${what}: The name provided has already been registered.`, 'InvalidModificationError')
    if (outcome === 3) throw new DOMException(`${what}: The document has registered as many properties as it may.`, 'QuotaExceededError')
    changed()
  },
}
