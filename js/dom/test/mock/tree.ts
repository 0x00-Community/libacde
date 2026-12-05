import { PropertySymbol, Window } from 'happy-dom'
import type { DomStats } from '../../src/native.ts'

export type HNode = any

export const NONE = -1
export const NS = ['http://www.w3.org/1999/xhtml', 'http://www.w3.org/2000/svg', 'http://www.w3.org/1998/Math/MathML']

export abstract class MockTree {
  readonly window: any
  readonly doc: any
  #next = 0
  #ids = new WeakMap<HNode, number>()
  #nodes = new Map<number, HNode>()
  readonly freed = new Set<number>()
  readonly pinned = new Set<number>()
  readonly shadowChildren = new WeakSet<HNode>()
  #templates = new WeakMap<HNode, HNode>()
  #created = new Set<number>()
  focus = { id: NONE, visible: false }
  selection = [NONE, 0, NONE, 0]
  selectionRanges = new Map<number, [number, number]>()
  view = { width: 1280, height: 800, scale: 1 }

  constructor() {
    this.window = new Window({ url: 'http://acde.local/', width: 1280, height: 800, settings: {
      disableJavaScriptEvaluation: true, disableCSSFileLoading: true, disableJavaScriptFileLoading: true, handleDisabledFileLoadingAsSuccess: true,
      navigation: { disableChildFrameNavigation: true, disableChildPageNavigation: true, disableMainFrameNavigation: true },
    } as never })
    this.doc = this.window.document
  }

  _id(node: HNode | null | undefined): number {
    if (!node) return NONE
    node = this._canon(node)
    let id = this.#ids.get(node)
    if (id === undefined) {
      id = this.#next++
      this.#ids.set(node, id)
      this.#nodes.set(id, node)
    }
    return id
  }

  _canon(node: HNode): HNode {
    return node[PropertySymbol.proxy as unknown as symbol] ?? node
  }

  _made(node: HNode): number {
    const id = this._id(node)
    this.#created.add(id)
    this.pinned.add(id)
    return id
  }

  _node(id: number): HNode {
    if (this.freed.has(id)) throw new Error(`NotFoundError: node ${id} was freed`)
    const node = this.#nodes.get(id)
    if (!node) throw new Error(`NotFoundError: no node ${id}`)
    return node
  }

  _ids(list: Iterable<HNode>): Uint32Array {
    return Uint32Array.from([...list].map((n) => this._id(n)))
  }

  _call<T>(fn: () => T): T {
    try {
      return fn()
    } catch (error: any) {
      const message = String(error?.message ?? error)
      const known = /^[A-Z][A-Za-z]*Error$/.test(error?.name ?? '') && error.name !== 'TypeError' ? error.name : null
      const name = known
        ?? (/hierarchy|parent of the node|child of itself|cannot be inserted|may not be inserted|only one element/i.test(message) ? 'HierarchyRequestError'
          : /not a valid selector|syntax|invalid selector/i.test(message) ? 'SyntaxError'
          : /invalid character|not a valid name|valid XML name/i.test(message) ? 'InvalidCharacterError'
          : /not a child|not found|does not exist/i.test(message) ? 'NotFoundError' : 'Error')
      throw new Error(`${name}: ${message}`)
    }
  }

  _root(node: HNode): HNode {
    let n = node
    while (n.parentNode) n = n.parentNode
    return n
  }

  _treeRoot(node: HNode): HNode {
    let n = this._canon(node)
    for (;;) {
      while (n.parentNode) n = this._canon(n.parentNode)
      const template = this.#templates.get(n)
      if (!template) return n
      n = template
    }
  }

  _content(template: HNode): HNode {
    const content = this._canon(template.content)
    this.#templates.set(content, this._canon(template))
    return content
  }

  _subtree(node: HNode, out: HNode[] = []): HNode[] {
    out.push(node)
    if (node.localName === 'template' && node.content) this._subtree(this._content(node), out)
    for (const child of [...node.childNodes]) this._subtree(child, out)
    return out
  }

  _maybeFree(node: HNode): void {
    const root = this._treeRoot(node)
    if (root === this.doc) return
    const all = this._subtree(root)
    if (all.some((n) => this.pinned.has(this.#ids.get(this._canon(n)) ?? NONE))) return
    for (const n of all) {
      const id = this.#ids.get(this._canon(n))
      if (id === undefined) continue
      this.#nodes.delete(id)
      this.#ids.delete(this._canon(n))
      this.freed.add(id)
    }
  }

  document(): number {
    return this._id(this.doc)
  }

  documentUrl = ''
  baseUrl = ''

  setDocumentUrl(url: string): void {
    this.documentUrl = url
  }

  setBaseUrl(url: string): void {
    this.baseUrl = url
  }

  environment = new Map<string, string>()

  setEnvironment(name: string, value: string | null): void {
    if (value === null) this.environment.delete(name)
    else this.environment.set(name, value)
  }

  parseDocument(html: string): void {
    const old = [...this.doc.childNodes]
    this.#docs.delete(this.document())
    this.doc.open()
    this.doc.write(html)
    this.doc.close()
    for (const node of old) this._maybeFree(node)
  }

  parseXmlDocument(text: string, contentType: string): void {
    const parsed = new this.window.DOMParser().parseFromString(text, contentType)
    const old = [...this.doc.childNodes]
    for (const node of old) this.doc.removeChild(node)
    for (const child of [...parsed.childNodes]) this.doc.appendChild(this.doc.adoptNode(child))
    this.#docs.set(this.document(), ['document', contentType, ''])
    for (const node of old) this._maybeFree(node)
  }

  viewport(): { width: number; height: number; scale: number } {
    return { ...this.view }
  }

  nodeType(id: number): number {
    return this.#docs.has(id) ? 9 : this._node(id).nodeType
  }
  parent(id: number): number {
    return this._id(this._node(id).parentNode)
  }
  firstChild(id: number): number {
    return this._id(this._node(id).firstChild)
  }
  lastChild(id: number): number {
    return this._id(this._node(id).lastChild)
  }
  nextSibling(id: number): number {
    return this._id(this._node(id).nextSibling)
  }
  previousSibling(id: number): number {
    return this._id(this._node(id).previousSibling)
  }
  childNodes(id: number): Uint32Array {
    return this._ids(this._node(id).childNodes)
  }
  children(id: number): Uint32Array {
    const node = this._node(id)
    return this._ids([...node.childNodes].filter((n: HNode) => n.nodeType === 1))
  }
  childCount(id: number): number {
    return this._node(id).childNodes.length
  }
  isConnected(id: number): boolean {
    return this._root(this._node(id)) === this.doc
  }
  ancestors(id: number): Uint32Array {
    const out: HNode[] = []
    for (let n = this._node(id).parentNode; n; n = n.parentNode) out.push(n)
    return this._ids(out)
  }
  describe(id: number): [number, number, boolean, string, number] {
    const node = this._node(id)
    this.pinned.add(id)
    const root = this._id(this._treeRoot(node))
    const doc = this.#docs.get(id)
    if (doc) return [9, 0, false, doc[0]!, root]
    const element = node.nodeType === 1
    return [node.nodeType, element ? this.namespace(id) : 0, this.isConnected(id), element ? node.localName : '', root]
  }
  treeRoots(ids: Uint32Array): Uint32Array {
    return Uint32Array.from(ids, (id) => (this.freed.has(id) ? NONE : this._id(this._treeRoot(this._node(id)))))
  }
  compareDocumentPosition(a: number, b: number): number {
    return this._node(a).compareDocumentPosition(this._node(b))
  }

  createElement(ns: number, localName: string): number {
    return this._call(() => this._made(ns === 0 ? this.doc.createElement(localName) : this.doc.createElementNS(NS[ns], localName)))
  }
  createText(data: string): number {
    return this._made(this.doc.createTextNode(data))
  }
  createComment(data: string): number {
    return this._made(this.doc.createComment(data))
  }
  createFragment(): number {
    return this._made(this.doc.createDocumentFragment())
  }
  createDocumentType(name: string, publicId: string, systemId: string): number {
    return this._made(this.doc.implementation.createDocumentType(name, publicId, systemId))
  }
  documentType(id: number): string[] {
    const node = this._node(id)
    return [node.name, node.publicId, node.systemId]
  }
  clone(id: number, deep: boolean): number {
    return this._made(this._node(id).cloneNode(deep))
  }

  _hostIncluding(ancestor: HNode, node: HNode): boolean {
    let n: HNode | undefined = this._canon(node)
    const a = this._canon(ancestor)
    while (n) {
      if (n === a) return true
      n = n.parentNode ? this._canon(n.parentNode) : this.#templates.get(n)
    }
    return false
  }

  _checkHost(parent: HNode, nodes: HNode[]): void {
    for (const node of nodes) {
      if (this._hostIncluding(node, parent)) throw new Error('HierarchyRequestError: the new child is a host-including ancestor of the parent')
    }
  }

  insertBefore(parent: number, child: number, reference: number): void {
    const p = this._node(parent), c = this._node(child)
    const r = reference === NONE ? null : this._node(reference)
    this._checkHost(p, [c])
    this.shadowChildren.delete(c)
    this._call(() => p.insertBefore(c, r))
  }
  setShadowChild(id: number, on: boolean): void {
    const node = this._node(id)
    if (on && node.parentNode) this.shadowChildren.add(node)
    else this.shadowChildren.delete(node)
  }
  remove(child: number): void {
    const node = this._node(child)
    this.shadowChildren.delete(node)
    if (!node.parentNode) return
    node.parentNode.removeChild(node)
    this._maybeFree(node)
  }
  replaceChildren(parent: number, ids: Uint32Array): Uint32Array | null {
    const p = this._node(parent)
    const old = [...p.childNodes]
    const nodes = [...ids].map((id) => this._node(id))
    this._checkHost(p, nodes)
    this._call(() => p.replaceChildren(...nodes))
    const removed = old.filter((node) => !node.parentNode)
    const pinned = this._pinnedUnder(removed)
    for (const node of removed) this._maybeFree(node)
    return pinned
  }

  localName(id: number): string {
    const node = this._node(id)
    return node.localName
  }
  namespace(id: number): number {
    const at = NS.indexOf(this._node(id).namespaceURI)
    return at < 0 ? 3 : at
  }
  namespaceURI(id: number): string {
    return this._node(id).namespaceURI ?? ''
  }
  prefix(id: number): string {
    return this._node(id).prefix ?? ''
  }
  attributesNS(id: number): string[] {
    const out: string[] = []
    for (const attr of [...this._node(id).attributes]) out.push(attr.namespaceURI ?? '', attr.prefix ?? '', attr.localName, attr.value)
    return out
  }
  getAttributeNS(id: number, namespace: string, localName: string): string | null {
    return this._node(id).getAttributeNS(namespace || null, localName)
  }
  setAttributeNS(id: number, namespace: string, prefix: string, localName: string, value: string): boolean {
    const node = this._node(id)
    const same = node.getAttributeNS(namespace || null, localName) === value
    this._call(() => node.setAttributeNS(namespace || null, prefix ? `${prefix}:${localName}` : localName, value))
    return !same
  }
  removeAttributeNS(id: number, namespace: string, localName: string): boolean {
    const node = this._node(id)
    const had = node.hasAttributeNS(namespace || null, localName)
    node.removeAttributeNS(namespace || null, localName)
    return had
  }
  #docs = new Map<number, string[]>()
  #owners = new Map<number, number>()
  createElementNS(namespace: string, prefix: string, localName: string): number {
    return this._call(() => this._made(this.doc.createElementNS(namespace || null, prefix ? `${prefix}:${localName}` : localName)))
  }
  createCDATASection(data: string): number {
    const xml = new this.window.DOMParser().parseFromString('<x/>', 'application/xml')
    return this._made(this.doc.adoptNode(xml.createCDATASection(data)))
  }
  createProcessingInstruction(target: string, data: string): number {
    return this._made(this.doc.createProcessingInstruction(target, data))
  }
  processingInstructionTarget(id: number): string {
    return this._node(id).target
  }
  scriptLine(): number {
    return 0
  }
  createDocument(kind: string, contentType: string, url: string): number {
    const id = this._made(this.doc.createDocumentFragment())
    this.#docs.set(id, [kind, contentType, url])
    return id
  }
  documentInfo(id: number): string[] {
    return this.#docs.get(id) ?? ['html', 'text/html', '']
  }
  parseXml(text: string, contentType: string, url: string): number {
    const parsed = new this.window.DOMParser().parseFromString(text, contentType)
    const id = this.createDocument('document', contentType, url)
    const fragment = this._node(id)
    for (const child of [...parsed.childNodes]) fragment.appendChild(this.doc.adoptNode(child))
    return id
  }
  ownerDocument(id: number): number {
    const root = this._id(this._root(this._node(id)))
    if (this.#docs.has(root)) return root
    return this.#owners.get(id) ?? this.document()
  }
  adopt(id: number, document: number): void {
    if (document === this.document()) this.#owners.delete(id)
    else this.#owners.set(id, document)
  }
  inHtmlDocument(id: number): boolean {
    return this.documentInfo(this.ownerDocument(id))[0] === 'html'
  }
  serializeXml(id: number): string {
    return new this.window.XMLSerializer().serializeToString(this._node(id))
  }
  getElementsByTagNameNS(root: number, namespace: string, localName: string): Uint32Array {
    const all = [...this._node(root).querySelectorAll('*')]
    const named = (el: HNode) => (namespace === '*' || (el.namespaceURI ?? '') === namespace) && (localName === '*' || el.localName === localName)
    return this._ids(all.filter(named))
  }
  getAttribute(id: number, name: string): string | null {
    return this._node(id).getAttribute(name)
  }
  setAttribute(id: number, name: string, value: string): boolean {
    const node = this._node(id)
    const same = node.getAttribute(name) === value
    this._call(() => node.setAttribute(name, value))
    // as the native side: an <img>'s src / srcset loads again even when set to the value it has, a crossorigin change
    // loads its src again
    const img = node.localName === 'img'
    if (img && (name === 'src' || name === 'srcset')) this._loadImage(id, value)
    if (img && name === 'crossorigin' && !same && node.getAttribute('src')) this._loadImage(id, node.getAttribute('src')!)
    return !same || name === 'value' || name === 'style' || (node.localName === 'canvas' && (name === 'width' || name === 'height')) || (img && (name === 'src' || name === 'srcset'))
  }
  removeAttribute(id: number, name: string): boolean {
    const node = this._node(id)
    const had = node.hasAttribute(name)
    node.removeAttribute(name)
    if (had && node.localName === 'img' && name === 'crossorigin' && node.getAttribute('src')) this._loadImage(id, node.getAttribute('src')!)
    if (had && node.localName === 'img' && name === 'src') this._dropImage(id)
    return had
  }
  hasAttribute(id: number, name: string): boolean {
    return this._node(id).hasAttribute(name)
  }
  attributes(id: number): string[] {
    const out: string[] = []
    for (const attr of [...this._node(id).attributes]) out.push(attr.name, attr.value)
    return out
  }
  id(id: number): string {
    return this._node(id).getAttribute('id') ?? ''
  }
  className(id: number): string {
    return this._node(id).getAttribute('class') ?? ''
  }

  data(id: number): string {
    return this._node(id).data
  }
  setData(id: number, data: string): void {
    this._node(id).data = data
  }

  textContent(id: number): string {
    return this._node(id).textContent ?? ''
  }
  _pinnedUnder(roots: HNode[]): Uint32Array | null {
    const out: number[] = []
    for (const root of roots) {
      for (const node of this._subtree(root)) {
        const id = this.#ids.get(this._canon(node))
        if (id !== undefined && this.pinned.has(id)) out.push(id)
      }
    }
    return out.length ? Uint32Array.from(out) : null
  }

  setTextContent(id: number, text: string): Uint32Array | null {
    const node = this._node(id)
    const old = node.nodeType === 1 || node.nodeType === 11 ? [...node.childNodes] : []
    node.textContent = text
    if (node.firstChild) this._id(node.firstChild)
    const pinned = this._pinnedUnder(old)
    for (const child of old) this._maybeFree(child)
    return pinned
  }
  innerText(id: number): string {
    return this._node(id).textContent ?? ''
  }
  innerHTML(id: number): string {
    return this._node(id).innerHTML
  }
  outerHTML(id: number): string {
    return this._node(id).outerHTML
  }
  parseFragment(context: number, html: string): number {
    const ctx = this._node(context)
    const template = this.doc.createElement('template')
    const svg = ctx.namespaceURI === NS[1]
    template.innerHTML = svg ? `<svg>${html}</svg>` : html
    const fragment = this.doc.createDocumentFragment()
    const source = svg ? template.content.firstChild : template.content
    for (const child of [...source.childNodes]) fragment.appendChild(child)
    return this._made(fragment)
  }
  templateContent(id: number): number {
    return this._id(this._content(this._node(id)))
  }
  parseInert(html: string, _url: string): number {
    const parsed = new this.window.DOMParser().parseFromString(html, 'text/html')
    const fragment = this.doc.createDocumentFragment()
    for (const child of [...parsed.childNodes]) fragment.appendChild(this.doc.adoptNode(child))
    return this._made(fragment)
  }

  querySelector(root: number, selector: string): number {
    return this._call(() => this._id(this._node(root).querySelector(selector)))
  }
  querySelectorAll(root: number, selector: string): Uint32Array {
    return this._call(() => this._ids(this._node(root).querySelectorAll(selector)))
  }
  matches(id: number, selector: string): boolean {
    return this._call(() => this._node(id).matches(selector))
  }
  closest(id: number, selector: string): number {
    return this._call(() => this._id(this._node(id).closest(selector)))
  }
  namedElement(name: string): number {
    if (!name) return NONE
    const quoted = JSON.stringify(name)
    return this._id(this.doc.querySelector([`[id=${quoted}]`, ...['embed', 'form', 'img', 'object'].map((tag) => `${tag}[name=${quoted}]`)].join(',')))
  }
  getElementById(id: string): number {
    return this._id(this.doc.getElementById(id))
  }
  getElementsByClassName(root: number, classNames: string): Uint32Array {
    const node = this._node(root)
    if (node.getElementsByClassName) return this._ids(node.getElementsByClassName(classNames))
    const selector = classNames.trim().split(/\s+/).filter(Boolean).map((c) => `.${c}`).join('')
    return selector ? this._ids(node.querySelectorAll(selector)) : new Uint32Array(0)
  }
  getElementsByTagName(root: number, name: string): Uint32Array {
    const node = this._node(root)
    return this._ids(node.getElementsByTagName ? node.getElementsByTagName(name) : node.querySelectorAll(name))
  }

  value(id: number): string {
    return this._node(id).value ?? ''
  }
  setValue(id: number, value: string): void {
    this._node(id).value = value
  }
  checked(id: number): boolean {
    return !!this._node(id).checked
  }
  setChecked(id: number, checked: boolean): void {
    this._node(id).checked = checked
  }
  selectedIndex(id: number): number {
    return this._node(id).selectedIndex
  }
  setSelectedIndex(id: number, index: number): void {
    this._node(id).selectedIndex = index
  }
  options(select: number): Uint32Array {
    const node = this._node(select)
    const list: HNode[] = []
    for (const child of node.children ?? []) {
      if (child.localName === 'option') list.push(child)
      else if (child.localName === 'optgroup') for (const inner of child.children) if (inner.localName === 'option') list.push(inner)
    }
    return this._ids(list)
  }
  optionSelected(option: number): boolean {
    return !!this._node(option).selected
  }
  setOptionSelected(option: number, selected: boolean): void {
    this._node(option).selected = selected
  }
  resetSelect(select: number): void {
    const node = this._node(select)
    for (const option of node.options) option.selected = option.hasAttribute('selected')
    if (!node.multiple && node.selectedIndex < 0 && node.options.length) node.selectedIndex = 0
  }
  listBox: (select: number, x: number, y: number) => number = () => -1
  listBoxOptionAt(select: number, x: number, y: number): number {
    return this.listBox(select, x, y)
  }
  picker = { select: NONE, active: -1, page: 8 }
  pickerHit: (x: number, y: number) => number = () => -2
  openPicker(select: number): boolean {
    const node = this._node(select)
    if (node.multiple || Number(node.getAttribute('size') ?? 0) > 1) return false
    this.picker = { select, active: node.selectedIndex, page: this.picker.page }
    return true
  }
  closePicker(): void {
    this.picker = { ...this.picker, select: NONE, active: -1 }
  }
  pickerState(): Float64Array {
    return Float64Array.of(this.picker.select, this.picker.active, this.picker.page)
  }
  pickerOptionAt(x: number, y: number): number {
    return this.picker.select === NONE ? -2 : this.pickerHit(x, y)
  }
  pickerOptionRect(_option: number): Float64Array | null {
    return null
  }
  setPickerActive(option: number): void {
    if (this.picker.select !== NONE) this.picker.active = option
  }
  setSelectionRange(id: number, start: number, end: number): void {
    this._node(id)
    this.selectionRanges.set(id, [start, end])
  }

  setFocus(id: number, visible: boolean): void {
    this.focus = { id, visible }
  }
  setActive(_id: number): void {
  }
  setSelection(anchorNode: number, anchorOffset: number, focusNode: number, focusOffset: number): void {
    this.selection = [anchorNode, anchorOffset, focusNode, focusOffset]
  }

  unpin(id: number): void {
    this.pinned.delete(id)
    const node = this.#nodes.get(id)
    if (node) this._maybeFree(node)
  }
  pinnedIn(root: number): Uint32Array {
    const out: number[] = []
    for (const node of this._subtree(this._node(root))) {
      const id = this.#ids.get(this._canon(node))
      if (id !== undefined && this.pinned.has(id)) out.push(id)
    }
    return Uint32Array.from(out)
  }

  onCommit: (() => void) | null = null

  commit(): void {
    this.onCommit?.()
    for (const id of this.#created) {
      const node = this.#nodes.get(id)
      if (node && !this.pinned.has(id)) this._maybeFree(node)
    }
    this.#created.clear()
  }

  stats(): DomStats {
    const none = { count: 0, totalMs: 0, maxMs: 0 }
    return {
      resolve: none, frame: none, frameLocked: none, resolveMs: 0, paintMs: 0, damageMs: 0, layersMs: 0, fragmentsRecorded: 0, fragmentsReused: 0,
      animating: false, nodes: this.#nodes.size, images: 0, imageBytes: 0, mallocBytes: 0,
    }
  }

  node(id: number): HNode {
    return this._node(id)
  }

  abstract _loadImage(id: number, src: string): void
  abstract _dropImage(id: number): void
}
