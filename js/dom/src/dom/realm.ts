import { bare, callOn } from '../core/primordials'
import { NONE, type DomNative, type NodeType, type Ns } from '../native'

export let dom: DomNative = null as unknown as DomNative
export let documentId = 0

export const CONNECTED = Symbol('connected')
export const GROUP = Symbol('group')
export const SLOT = Symbol('slot')
export const HOLDER = Symbol('holder')

export interface Wrapper {
  [CONNECTED]: boolean;
  [GROUP]: Group | null;
  [SLOT]: number;
  [HOLDER]?: Wrapper
}

type WrapperClass = new () => Wrapper

export class Group {
  readonly members: Wrapper[] = []
  orphaned = false

  constructor(public root: number) {}
}

const DOCUMENT_GROUP = new Group(NONE)
const GONE = NONE >>> 0

const strong = new Map<number, Wrapper>()
const weak = new Map<number, WeakRef<Wrapper>>()
const orphans = new Map<number, WeakRef<Group>>()
let orphanSweep = 64
const collected = new FinalizationRegistry<number>((id) => {
  const ref = weak.get(id)
  if (ref?.deref()) return
  if (ref) weak.delete(id)
  if (!strong.has(id)) dom.unpin(id)
})

function groupAt(root: number): Group | undefined {
  const top = existing(root)
  if (top) {
    const group = top[GROUP]
    return group !== null && group !== DOCUMENT_GROUP && group.root === root ? group : undefined
  }
  const ref = orphans.get(root)
  if (!ref) return undefined
  const group = ref.deref()
  if (!group || group.root !== root) orphans.delete(root)
  return group?.root === root ? group : undefined
}

function orphan(group: Group): void {
  group.orphaned = true
  orphans.set(group.root, new WeakRef(group))
  if (orphans.size < orphanSweep) return
  for (const [root, ref] of orphans) if (ref.deref()?.root !== root) orphans.delete(root)
  orphanSweep = Math.max(64, orphans.size * 2)
}

function newGroup(root: number, top = existing(root)): Group {
  const group = new Group(root)
  if (top) relocate(top, group)
  else orphan(group)
  return group
}

function drop(group: Group): void {
  if (!group.orphaned) return
  group.orphaned = false
  if (orphans.get(group.root)?.deref() === group) orphans.delete(group.root)
}

function rekey(group: Group, root: number, top = existing(root)): void {
  drop(group)
  group.root = root
  if (!top) orphan(group)
}

function enter(group: Group, node: Wrapper): void {
  if (group === DOCUMENT_GROUP) strong.set(idOf(node), node)
  else node[SLOT] = group.members.push(node) - 1
  node[GROUP] = group
}

function leave(node: Wrapper): void {
  const group = node[GROUP]
  if (group === DOCUMENT_GROUP) {
    const id = idOf(node)
    strong.delete(id)
    if (weak.get(id)?.deref() !== node) weak.set(id, new WeakRef(node))
  } else if (group) {
    const members = group.members
    const last = members.pop()!
    if (last !== node) {
      const slot = node[SLOT]
      members[slot] = last
      last[SLOT] = slot
    }
    if (members.length === 0) drop(group)
  }
  node[GROUP] = null
}

function relocate(node: Wrapper, group: Group | null): void {
  if (node[GROUP] === group) return
  leave(node)
  if (group) enter(group, node)
}

function relocateAll(ids: ArrayLike<number>, group: Group): void {
  for (let i = 0; i < ids.length; i++) {
    const node = existing(ids[i]!)
    if (node) relocate(node, group)
  }
}

function detachedGroup(root: number): Group {
  return groupAt(root) ?? newGroup(root)
}

function groupOf(node: Wrapper): Group {
  return node[GROUP] ?? newGroup(idOf(node), node)
}

function merge(from: Group, into: Group): void {
  let source = from, target = into
  if (target !== DOCUMENT_GROUP && source.members.length > target.members.length) {
    source = into
    target = from
    drop(source)
    rekey(target, into.root)
  } else drop(source)
  for (const node of source.members) enter(target, node)
  source.members.length = 0
}

function takeInto(parent: Wrapper, from: Group): void {
  const to = parent[GROUP]
  if (to) merge(from, to)
  else {
    rekey(from, idOf(parent), parent)
    enter(from, parent)
  }
}

export function joined(target: Wrapper, node: Wrapper, pinned: ArrayLike<number> | null): void {
  const parent = target[HOLDER] ?? target
  const from = node[GROUP]
  if (from === null) {
    enter(groupOf(parent), node)
    return
  }
  if (from === parent[GROUP]) return
  if (from !== DOCUMENT_GROUP && from.root === idOf(node)) takeInto(parent, from)
  else relocateAll(pinned ?? dom.pinnedIn(idOf(node)), groupOf(parent))
}

function fragmentGroup(fragment: number): [Wrapper | undefined, Group | null] {
  const own = existing(fragment)
  return [own, own ? own[GROUP] : (groupAt(fragment) ?? null)]
}

export function fragmentHolds(fragment: number): boolean {
  const [own, group] = fragmentGroup(fragment)
  return group !== null && (group === DOCUMENT_GROUP || group.root !== fragment || group.members.length > (own ? 1 : 0))
}

export function fragmentSpans(fragment: number): boolean {
  const group = fragmentGroup(fragment)[1]
  return group !== null && (group === DOCUMENT_GROUP || group.root !== fragment)
}

export function emptiedInto(target: Wrapper, fragment: number, pinned: ArrayLike<number> | null): void {
  const parent = target[HOLDER] ?? target
  const [own, from] = fragmentGroup(fragment)
  if (from === null) return
  if (from !== DOCUMENT_GROUP && from.root === fragment) {
    if (own && from.members.length === 1) return
    takeInto(parent, from)
    if (own) leave(own)
    return
  }
  if (!pinned) return
  const group = groupOf(parent)
  for (let i = 0; i < pinned.length; i++) {
    const id = pinned[i]!
    const node = id === fragment ? undefined : existing(id)
    if (node) relocate(node, group)
  }
}

export function separated(root: number, pinned: ArrayLike<number> | null): void {
  const own = existing(root)
  if (own) {
    const from = own[GROUP]
    if (from === null || (from !== DOCUMENT_GROUP && from.root === root)) return
    if (from !== DOCUMENT_GROUP && from.members.length === 1) {
      leave(own)
      return
    }
  }
  const ids = pinned ?? dom.pinnedIn(root)
  if (ids.length === 0) return
  if (own && ids.length === 1 && ids[0] === root) {
    leave(own)
    return
  }
  const group = newGroup(root)
  relocateAll(ids, group)
  if (group.members.length === 0) drop(group)
}

export function rehome(ids: Uint32Array): void {
  if (ids.length === 0) return
  const roots = dom.treeRoots(ids)
  for (let i = 0; i < ids.length; i++) {
    const root = roots[i]!
    const node = root === GONE ? undefined : existing(ids[i]!)
    if (!node) continue
    const now = node[GROUP]
    if (root === documentId) relocate(node, DOCUMENT_GROUP)
    else if (now !== null && now !== DOCUMENT_GROUP && now.root === root) continue
    else if (root === idOf(node)) relocate(node, groupAt(root) ?? null)
    else relocate(node, detachedGroup(root))
  }
}

export let version = 0
export let treeVersion = 0
export function changed(): void {
  version++
}
export function treeChanged(): void {
  version++
  treeVersion++
}

export let layoutEpoch = 0
export function moved(): void {
  layoutEpoch++
}

let creating = NONE
let creatingConnected = false
let creatingRoot = NONE
let shaping: ProxyHandler<Wrapper> | null = null

export function exotic<T extends object>(handler: ProxyHandler<T>): void {
  if (creating !== NONE) shaping = handler as ProxyHandler<Wrapper>
}

export function adopt<T extends Wrapper>(wrapper: T): T {
  const id = creating
  if (id === NONE) throw new TypeError('Illegal constructor')
  creating = NONE
  recordId(wrapper, id)
  wrapper[CONNECTED] = creatingConnected
  wrapper[GROUP] = null
  wrapper[SLOT] = -1
  let outer = wrapper
  if (shaping) {
    outer = new Proxy(wrapper, shaping as ProxyHandler<T>)
    recordId(outer, id)
    shaping = null
  }
  const root = creatingRoot
  if (root === documentId) enter(DOCUMENT_GROUP, outer)
  else {
    weak.set(id, new WeakRef(outer))
    if (root !== id) enter(detachedGroup(root), outer)
    else if (orphans.size) {
      const group = orphans.get(id)?.deref()
      if (group?.root === id) {
        drop(group)
        enter(group, outer)
      }
    }
  }
  collected.register(outer, id)
  return outer
}

export function nodeConstructing(): boolean {
  return creating !== NONE
}

export function constructing(id: number, connected = false, root = id): void {
  creating = id
  creatingConnected = connected
  creatingRoot = root
  shaping = null
}

export function construct<T>(cls: new () => T, id: number, connected = false, root = id): T {
  constructing(id, connected, root)
  try {
    return new cls()
  } finally {
    shaping = null
    if (creating === id) {
      creating = NONE
      if (!existing(id)) dom.unpin(id)
    }
  }
}

export const classes = {
  of: null as unknown as (type: NodeType, ns: Ns, local: string) => WrapperClass,
}

export function existing(id: number): Wrapper | undefined {
  const node = strong.get(id)
  if (node) return node
  return weak.get(id)?.deref()
}

export function wrap<T = Wrapper>(id: number): T | null {
  if (id < 0) return null
  const node = existing(id)
  if (node) return node as T
  const [type, ns, connected, local, root] = dom.describe(id)
  return construct(classes.of(type, ns, local), id, connected, root) as T
}

const ids = new WeakMap<object, number>()
const lookupId = WeakMap.prototype.get.bind(ids) as (node: unknown) => number | undefined
const recordId = WeakMap.prototype.set.bind(ids) as (node: object, id: number) => unknown
const knownId = WeakMap.prototype.has.bind(ids) as (node: unknown) => boolean

export function idOf(node: unknown): number {
  return lookupId(node) ?? NONE
}

export function hasId(node: unknown): boolean {
  return knownId(node)
}

export function setId(node: object, id: number): void {
  recordId(node, id)
}

export const lifecycle = {
  connected: [] as ((node: Wrapper) => void)[],
  disconnected: [] as ((node: Wrapper) => void)[],
}

export function connect(ids: ArrayLike<number>): void {
  const hooks = lifecycle.connected
  for (let i = 0; i < ids.length; i++) {
    const node = existing(ids[i]!)
    if (!node || node[CONNECTED]) continue
    node[CONNECTED] = true
    for (const hook of hooks) hook(node)
  }
}

export function disconnect(ids: ArrayLike<number>): void {
  const hooks = lifecycle.disconnected
  for (let i = 0; i < ids.length; i++) {
    const node = existing(ids[i]!)
    if (!node || !node[CONNECTED]) continue
    node[CONNECTED] = false
    for (const hook of hooks) hook(node)
  }
}

let rootsVersion = -1
let root = NONE
let head = NONE
let body = NONE

export function roots(): void {
  if (rootsVersion === treeVersion) return
  rootsVersion = treeVersion
  root = documentElementOf(documentId)
  head = root === NONE ? NONE : childNamed(root, 'head')
  body = root === NONE ? NONE : childNamed(root, 'body', 'frameset')
}

export function documentElementOf(id: number): number {
  const children = dom.children(id)
  return children.length ? children[0]! : NONE
}

export function childNamed(parent: number, name: string, other = name): number {
  const children = dom.children(parent)
  for (let i = 0; i < children.length; i++) {
    const local = dom.localName(children[i]!)
    if (local === name || local === other) return children[i]!
  }
  return NONE
}

export function rootElementId(): number {
  roots()
  return root
}

export function headId(): number {
  roots()
  return head
}

export function bodyId(): number {
  roots()
  return body
}

const STATE_CALLS = ['setFocus', 'setActive', 'setValue', 'setChecked', 'setSelectedIndex'] as const

export function bindDom(d: DomNative): void {
  const state: Partial<DomNative> = {}
  for (const name of STATE_CALLS) {
    const call = d[name] as (...args: unknown[]) => void
    ;(state as Record<string, unknown>)[name] = (...args: unknown[]) => {
      callOn(d, call, ...args)
      layoutEpoch++
    }
  }
  dom = bare({ ...d, ...state })
  documentId = d.document()
  DOCUMENT_GROUP.root = documentId
}

export function wrapperStats(): { strong: number; weak: number; orphans: number } {
  return { strong: strong.size, weak: weak.size, orphans: orphans.size }
}

export function wrapperGroup(id: number): { readonly root: number } | null {
  return existing(id)?.[GROUP] ?? null
}

export function strongIds(): number[] {
  return [...strong.keys()]
}

export function inner<T extends object, K extends keyof T>(node: T, key: K): T[K] {
  return Reflect.get(Object.getPrototypeOf(node) as object, key, node) as T[K]
}
