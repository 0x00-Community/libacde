import assert from 'node:assert/strict'
import { test } from 'node:test'
import { XPathEvaluator, XPathResult } from '../src/dom/xpath/result.ts'
import type { XNode } from '../src/dom/xpath/nodes.ts'

const HTML_NS = 'http://www.w3.org/1999/xhtml'

interface Fake extends XNode {
  parentNode: Fake | null
  readonly childNodes: Fake[]
  readonly attributes: Fake[]
  ownerElement: Fake | null
  readonly id?: string
}

function node(nodeType: number, nodeName: string, nodeValue: string | null = null): Fake {
  return {
    nodeType, nodeName, nodeValue, localName: nodeType <= 2 ? nodeName : null, prefix: null, namespaceURI: nodeType === 1 ? HTML_NS : null,
    parentNode: null, childNodes: [], attributes: [], ownerElement: null,
    get textContent() {
      return nodeType === 1 ? this.childNodes.map((c) => c.textContent ?? '').join('') : nodeValue
    },
  }
}

function el(name: string, attrs: Record<string, string>, ...children: (Fake | string)[]): Fake {
  const element = node(1, name)
  for (const [key, value] of Object.entries(attrs)) element.attributes.push({ ...node(2, key, value), ownerElement: element })
  for (const child of children) {
    const kid = typeof child === 'string' ? node(3, '#text', child) : child
    kid.parentNode = element
    element.childNodes.push(kid)
  }
  return element
}

function tree() {
  const button = el('button', { 'hx-on:click': 'go()', id: 'b' }, 'Go')
  const span = el('span', { 'data-hx-on:load': 'x()' }, ' a  b ')
  const plain = el('p', { class: 'note' }, 'plain')
  const list = el('ul', {}, el('li', {}, 'one'), el('li', { class: 'on' }, 'two'), el('li', {}, 'three'))
  const body = el('body', {}, button, el('div', { id: 'd' }, span, plain), list)
  const document = node(9, '#document')
  const html = el('html', {}, body)
  html.parentNode = document
  document.childNodes.push(html)
  return { document, body, button, span, plain, list }
}

const xpath = new XPathEvaluator()
const T = XPathResult as unknown as Readonly<Record<string, number>>
const snapshot = (expr: string, at: XNode) => {
  const result = xpath.evaluate(expr, at, null, T.ORDERED_NODE_SNAPSHOT_TYPE)
  return Array.from({ length: result.snapshotLength }, (_, i) => result.snapshotItem(i) as Fake)
}
const text = (nodes: Fake[]) => nodes.map((n) => n.textContent)

test('the HTMX hx-on scan finds the elements with an hx-on: or data-hx-on: attribute, in document order', () => {
  const { body, button, span } = tree()
  const found = snapshot('.//*[@*[starts-with(name(), "hx-on:") or starts-with(name(), "data-hx-on:")]]', body)
  assert.deepEqual(found, [button, span])
})

test('paths, axes and predicates: position, last(), comparisons, nested predicates and unions', () => {
  const { document, body, list, plain } = tree()
  assert.deepEqual(text(snapshot('//li[2]', document)), ['two'])
  assert.deepEqual(text(snapshot('//li[last()]', document)), ['three'])
  assert.deepEqual(text(snapshot('//li[position() > 1]', document)), ['two', 'three'])
  assert.deepEqual(text(snapshot("//li[@class='on']/following-sibling::li", document)), ['three'])
  assert.deepEqual(text(snapshot("//li[@class='on']/preceding-sibling::*", document)), ['one'])
  assert.deepEqual(snapshot('/html/body/ul', document), [list])
  assert.deepEqual(text(snapshot('//p | //li[1]', document)), ['plain', 'one'], 'a union in document order')
  assert.deepEqual(snapshot("//*[li[text()='two']]", document), [list])
  assert.deepEqual(snapshot('..', plain).map((n) => n.id ?? n.attributes[0]?.nodeValue), ['d'])
  assert.deepEqual(snapshot('ancestor::body', plain), [body])
  assert.deepEqual(snapshot('self::node()', plain), [plain])
  assert.equal(snapshot('//BUTTON', document).length, 1, 'HTML element names match without case')
  assert.equal(snapshot('//li[1][@class]', document).length, 0, 'predicates apply in turn')
})

test('each result type reads its own value and refuses the others', () => {
  const { document, list } = tree()
  assert.equal(xpath.evaluate('count(//li)', document, null, T.NUMBER_TYPE).numberValue, 3)
  assert.equal(xpath.evaluate('normalize-space(//span)', document, null, T.STRING_TYPE).stringValue, 'a b')
  assert.equal(xpath.evaluate('concat(name(//ul), "-", string-length("abc"))', document, null, T.STRING_TYPE).stringValue, 'ul-3')
  assert.equal(xpath.evaluate('contains(//p, "lai") and not(false())', document, null, T.BOOLEAN_TYPE).booleanValue, true)
  assert.equal(xpath.evaluate('//ul', document, null, T.FIRST_ORDERED_NODE_TYPE).singleNodeValue, list)
  const any = xpath.evaluate('//li', document, null, T.ANY_TYPE)
  assert.equal(any.resultType, T.UNORDERED_NODE_ITERATOR_TYPE)
  const iterated = [any.iterateNext(), any.iterateNext(), any.iterateNext(), any.iterateNext()] as (Fake | null)[]
  assert.deepEqual(iterated.map((n) => n?.textContent ?? null), ['one', 'two', 'three', null])
  assert.equal(xpath.evaluate('1 + 2 * 3', document, null, T.ANY_TYPE).numberValue, 7)
  assert.throws(() => any.snapshotLength, TypeError)
  assert.throws(() => xpath.evaluate('count(//li)', document, null, T.ORDERED_NODE_SNAPSHOT_TYPE), TypeError)
  const expression = xpath.createExpression('//li[@class]')
  assert.equal(expression.evaluate(document, T.ORDERED_NODE_SNAPSHOT_TYPE).snapshotLength, 1)
})

test('what the subset does not know is a SyntaxError, not an empty result', () => {
  const { document } = tree()
  for (const expr of ['//li[', 'unknown()', '$var', 'namespace::x', '//li]', '"open', 'processing-instruction()']) {
    assert.throws(() => xpath.evaluate(expr, document, null, 0), (e: Error) => e.name === 'SyntaxError', expr)
  }
})
