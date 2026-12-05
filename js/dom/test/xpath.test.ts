import assert from 'node:assert/strict'
import { test } from 'node:test'
import { callsOf, page, type Web } from './harness.ts'

const DOC = '<!doctype html><html><head><title>T</title></head><body>'
  + '<div id="a" class="x"><p id="p1">one</p><p id="p2">two <b id="b1">bold</b></p><!--c1--><p id="p3" data-n="3">three</p></div>'
  + '<ul id="list"><li id="l1">1</li><li id="l2">2</li><li id="l3">3</li><li id="l4">4</li></ul>'
  + '<section id="s" hx-on:click="go()" data-hx-on:keyup="k()"><span id="sp">x</span></section>'
  + '</body></html>'

const HELPERS = `
globalThis.label = (n) => n === null ? null
  : n.nodeType === 2 ? '@' + n.name
  : n.nodeType === 1 ? (n.id ? n.localName + '#' + n.id : n.localName)
  : n.nodeType === 3 || n.nodeType === 4 ? JSON.stringify(n.data)
  : n.nodeType === 8 ? '<!--' + n.data + '-->'
  : n.nodeType === 7 ? '<?' + n.target + '?>'
  : n.nodeName
globalThis.nodes = (expr, ctx = document, resolver = null) => {
  const r = document.evaluate(expr, ctx, resolver, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE, null)
  const out = []
  for (let i = 0; i < r.snapshotLength; i++) out.push(label(r.snapshotItem(i)))
  return out
}
globalThis.value = (expr, ctx = document) => {
  const r = document.evaluate(expr, ctx, null, XPathResult.ANY_TYPE, null)
  switch (r.resultType) {
    case 1: return Object.is(r.numberValue, -0) ? '-0' : Number.isFinite(r.numberValue) ? r.numberValue : String(r.numberValue)
    case 2: return r.stringValue
    case 3: return r.booleanValue
    default: { const out = []; for (let n = r.iterateNext(); n; n = r.iterateNext()) out.push(label(n)); return out }
  }
}
globalThis.failure = (fn) => { try { fn(); return 'no error' } catch (e) { return e.constructor.name + ':' + e.name } }
`

async function xpathPage(html = DOC): Promise<Web> {
  const web = await page(html)
  web.run(HELPERS)
  return web
}

const nodes = (web: Web, expr: string, ctx = 'document') => web.json<(string | null)[]>(`nodes(${JSON.stringify(expr)}, ${ctx})`)
const value = (web: Web, expr: string, ctx = 'document') => web.json<unknown>(`value(${JSON.stringify(expr)}, ${ctx})`)
const failure = (web: Web, code: string) => web.run<string>(`failure(() => { ${code} })`)

test('XPath interfaces have the Web IDL shape browsers expose', async () => {
  using web = await xpathPage()
  assert.equal(web.run('typeof XPathEvaluator'), 'function')
  assert.equal(web.run('typeof XPathNSResolver'), 'undefined')
  assert.equal(web.run('Object.prototype.toString.call(new XPathEvaluator())'), '[object XPathEvaluator]')
  assert.equal(web.run("Object.prototype.toString.call(document.createExpression('1'))"), '[object XPathExpression]')
  assert.equal(web.run("Object.prototype.toString.call(document.evaluate('1', document))"), '[object XPathResult]')
  assert.equal(failure(web, 'new XPathResult()'), 'TypeError:TypeError')
  assert.equal(failure(web, 'new XPathExpression()'), 'TypeError:TypeError')
  assert.deepEqual(web.json(`['ANY_TYPE', 'NUMBER_TYPE', 'STRING_TYPE', 'BOOLEAN_TYPE', 'UNORDERED_NODE_ITERATOR_TYPE', 'ORDERED_NODE_ITERATOR_TYPE',
    'UNORDERED_NODE_SNAPSHOT_TYPE', 'ORDERED_NODE_SNAPSHOT_TYPE', 'ANY_UNORDERED_NODE_TYPE', 'FIRST_ORDERED_NODE_TYPE'].map((k) => [XPathResult[k], XPathResult.prototype[k]])`),
  [[0, 0], [1, 1], [2, 2], [3, 3], [4, 4], [5, 5], [6, 6], [7, 7], [8, 8], [9, 9]])
  assert.deepEqual(web.json('[document.evaluate.length, document.createExpression.length, document.createNSResolver.length, XPathEvaluator.prototype.evaluate.length, XPathExpression.prototype.evaluate.length]'), [2, 1, 1, 2, 1])
  const keys = web.json<string[]>('Object.keys(XPathResult.prototype)')
  for (const key of ['resultType', 'numberValue', 'stringValue', 'booleanValue', 'singleNodeValue', 'invalidIteratorState', 'snapshotLength', 'iterateNext', 'snapshotItem', 'ANY_TYPE']) assert.ok(keys.includes(key), key)
  assert.ok(web.json<string[]>('Object.keys(XPathEvaluator.prototype)').includes('evaluate'))
  assert.ok(web.json<string[]>('(() => { const k = []; for (const key in document) k.push(key); return k })()').includes('evaluate'))
  assert.equal(web.run("document.createNSResolver(document.body) === document.body"), true)
  assert.equal(web.run("new XPathEvaluator().createNSResolver(document.body) === document.body"), true)
  assert.equal(failure(web, 'document.evaluate("1")'), 'TypeError:TypeError')
  assert.equal(failure(web, 'document.createExpression()'), 'TypeError:TypeError')
  assert.equal(failure(web, 'document.createNSResolver({})'), 'TypeError:TypeError')
  assert.equal(web.run("new XPathEvaluator().evaluate('count(//li)', document).numberValue"), 4)
  assert.equal(web.run("document.createExpression('count(//p)').evaluate(document).numberValue"), 3)
  assert.equal(web.run("new XPathEvaluator().createExpression('string(//title)').evaluate(document, XPathResult.STRING_TYPE).stringValue"), 'T')
})

test('XPath walks all thirteen axes, reverse axes count positions backwards', async () => {
  using web = await xpathPage()
  assert.deepEqual(nodes(web, '//p'), ['p#p1', 'p#p2', 'p#p3'])
  assert.deepEqual(nodes(web, '//p[1]'), ['p#p1'])
  assert.deepEqual(nodes(web, '//*[last()]'), ['html', 'title', 'body', 'b#b1', 'p#p3', 'li#l4', 'section#s', 'span#sp'])
  assert.deepEqual(nodes(web, '//li[position() < 3]'), ['li#l1', 'li#l2'])
  assert.deepEqual(nodes(web, '/descendant-or-self::li'), ['li#l1', 'li#l2', 'li#l3', 'li#l4'])
  assert.deepEqual(nodes(web, '(//li)[last()]'), ['li#l4'])
  assert.deepEqual(nodes(web, '//ul/li[last()]'), ['li#l4'])
  assert.deepEqual(nodes(web, "id('p2')/following-sibling::*"), ['p#p3'])
  assert.deepEqual(nodes(web, "id('p2')/following-sibling::node()"), ['<!--c1-->', 'p#p3'])
  assert.deepEqual(nodes(web, "id('p3')/preceding-sibling::*[1]"), ['p#p2'])
  assert.deepEqual(nodes(web, "id('p3')/preceding-sibling::p[last()]"), ['p#p1'])
  assert.deepEqual(nodes(web, "id('p3')/preceding-sibling::node()"), ['p#p1', 'p#p2', '<!--c1-->'])
  assert.deepEqual(nodes(web, "id('b1')/ancestor::*"), ['html', 'body', 'div#a', 'p#p2'])
  assert.deepEqual(nodes(web, "id('b1')/ancestor::*[1]"), ['p#p2'])
  assert.deepEqual(nodes(web, "id('b1')/ancestor::node()[last()]"), ['#document'])
  assert.deepEqual(nodes(web, "id('b1')/ancestor-or-self::*[2]"), ['p#p2'])
  assert.deepEqual(nodes(web, "id('b1')/preceding::p"), ['p#p1'])
  assert.deepEqual(nodes(web, "id('b1')/preceding::*[1]"), ['p#p1'])
  assert.deepEqual(nodes(web, "id('b1')/preceding::text()"), ['"T"', '"one"', '"two "'])
  assert.deepEqual(nodes(web, "id('p1')/following::*"), ['p#p2', 'b#b1', 'p#p3', 'ul#list', 'li#l1', 'li#l2', 'li#l3', 'li#l4', 'section#s', 'span#sp'])
  assert.deepEqual(nodes(web, "id('l3')/following::*[2]"), ['section#s'])
  assert.deepEqual(nodes(web, "id('p2')/descendant::text()"), ['"two "', '"bold"'])
  assert.deepEqual(nodes(web, "id('p2')/descendant-or-self::node()"), ['p#p2', '"two "', 'b#b1', '"bold"'])
  assert.deepEqual(nodes(web, "id('b1')/parent::p"), ['p#p2'])
  assert.deepEqual(nodes(web, "id('b1')/.."), ['p#p2'])
  assert.deepEqual(nodes(web, "id('b1')/self::b"), ['b#b1'])
  assert.deepEqual(nodes(web, "id('b1')/self::p"), [])
  assert.deepEqual(nodes(web, '//comment()'), ['<!--c1-->'])
  assert.deepEqual(nodes(web, "id('p3')/@*"), ['@id', '@data-n'])
  assert.deepEqual(nodes(web, "id('p3')/attribute::data-n/.."), ['p#p3'])
  assert.deepEqual(nodes(web, "id('p3')/@data-n/ancestor::*[1]"), ['p#p3'])
  assert.deepEqual(nodes(web, "id('p3')/@data-n/following::*[1]"), ['ul#list'])
  assert.deepEqual(nodes(web, "id('p3')/@data-n/preceding::p"), ['p#p1', 'p#p2'])
  assert.deepEqual(nodes(web, "id('a')/@class/following::text()[1]"), ['"one"'])
  assert.deepEqual(nodes(web, '//namespace::*'), [])
  assert.deepEqual(nodes(web, '/'), ['#document'])
  assert.deepEqual(nodes(web, '/html/body/div'), ['div#a'])
  assert.deepEqual(nodes(web, '//li[. = "2"]'), ['li#l2'])
  assert.deepEqual(nodes(web, '//li[number(.) > 2]'), ['li#l3', 'li#l4'])
  assert.deepEqual(nodes(web, '//*[@id="l3"]/following-sibling::li'), ['li#l4'])
  assert.deepEqual(nodes(web, '//li[2]/following-sibling::li[1] | //li[1]'), ['li#l1', 'li#l3'])
  assert.deepEqual(nodes(web, '//p/text()'), ['"one"', '"two "', '"three"'])
  assert.deepEqual(nodes(web, '//p//text()'), ['"one"', '"two "', '"bold"', '"three"'])
  assert.deepEqual(nodes(web, '//p[b]'), ['p#p2'])
  assert.deepEqual(nodes(web, '//p[not(@data-n)][last()]'), ['p#p2'])
  assert.deepEqual(nodes(web, '//p[@id][2]'), ['p#p2'])
  assert.deepEqual(nodes(web, '//body/*/*[1]'), ['p#p1', 'li#l1', 'span#sp'])
  assert.deepEqual(nodes(web, "id('b1')/ancestor::*/child::*[1]"), ['head', 'div#a', 'p#p1', 'b#b1'])
})

test('XPath unions are in document order without duplicates; filters run in document order', async () => {
  using web = await xpathPage()
  assert.deepEqual(nodes(web, "id('p3') | id('p1') | id('p1')"), ['p#p1', 'p#p3'])
  assert.deepEqual(nodes(web, '(//li | //p)[1]'), ['p#p1'])
  assert.deepEqual(nodes(web, '//li | //p | //b'), ['p#p1', 'p#p2', 'b#b1', 'p#p3', 'li#l1', 'li#l2', 'li#l3', 'li#l4'])
  assert.deepEqual(nodes(web, "(id('b1')/ancestor::*)[1]"), ['html'])
  assert.deepEqual(nodes(web, "(id('b1')/ancestor::*)[last()]"), ['p#p2'])
  assert.deepEqual(nodes(web, "id('p3')/@* | id('p3')"), ['p#p3', '@id', '@data-n'])
  assert.deepEqual(nodes(web, '//li/.. | //ul'), ['ul#list'])
  assert.deepEqual(nodes(web, "id('l1 l3  p1')"), ['p#p1', 'li#l1', 'li#l3'])
  assert.deepEqual(nodes(web, "id('nope')"), [])
  assert.deepEqual(nodes(web, '//li/../li[3]'), ['li#l3'])
})

test('XPath core functions follow XPath 1.0', async () => {
  using web = await xpathPage()
  const cases: [string, unknown][] = [
    ['count(//li)', 4],
    ['count(//li[position() = last()])', 1],
    ["string(id('p2'))", 'two bold'],
    ["string(id('nope'))", ''],
    ["concat('a', 'b', 'c')", 'abc'],
    ["starts-with('abc', 'ab')", true],
    ["starts-with('abc', '')", true],
    ["contains('abc', 'd')", false],
    ["substring-before('1999/04/01', '/')", '1999'],
    ["substring-after('1999/04/01', '/')", '04/01'],
    ["substring-after('abc', '')", 'abc'],
    ["substring('12345', 2, 3)", '234'],
    ["substring('12345', 2)", '2345'],
    ["substring('12345', 1.5, 2.6)", '234'],
    ["substring('12345', 0, 3)", '12'],
    ["substring('12345', 0 div 0, 3)", ''],
    ["substring('12345', 1, 0 div 0)", ''],
    ["substring('12345', -42, 1 div 0)", '12345'],
    ["substring('12345', -1 div 0, 1 div 0)", ''],
    ["string-length('abc')", 3],
    ["string-length(id('p2'))", 8],
    ["normalize-space('  a \t\n b  ')", 'a b'],
    ["translate('bar', 'abc', 'ABC')", 'BAr'],
    ["translate('--aaa--', 'abc-', 'ABC')", 'AAA'],
    ["translate('aaa', 'aa', 'xy')", 'xxx'],
    ['boolean(//li)', true],
    ['boolean(//nothing)', false],
    ["boolean('')", false],
    ['boolean(0 div 0)', false],
    ["not('a')", false],
    ['true() and not(false())', true],
    ["number('  12  ')", 12],
    ["number('1e3')", 'NaN'],
    ["number('-1.5')", -1.5],
    ["number('- 1')", 'NaN'],
    ["number('+1')", 'NaN'],
    ["number('.5')", 0.5],
    ["number('')", 'NaN'],
    ['number(true())', 1],
    ['sum(//li)', 10],
    ['sum(//p)', 'NaN'],
    ['floor(-1.5)', -2],
    ['ceiling(-1.5)', -1],
    ['ceiling(-0.5)', '-0'],
    ['round(2.5)', 3],
    ['round(-2.5)', -2],
    ['round(-0.4)', '-0'],
    ["string(round(-0.4))", '0'],
    ['1 div 0', 'Infinity'],
    ['-1 div 0', '-Infinity'],
    ['0 div 0', 'NaN'],
    ['string(0 div 0)', 'NaN'],
    ['string(1 div 0)', 'Infinity'],
    ['string(-1 div 0)', '-Infinity'],
    ['string(-0)', '0'],
    ['string(1.0)', '1'],
    ['string(-2.50)', '-2.5'],
    ['string(1000000 * 1000000 * 1000000 * 1000)', '1000000000000000000000'],
    ['string(1 div 10000000)', '0.0000001'],
    ['string(0.1 + 0.2)', '0.30000000000000004'],
    ['5 mod 2', 1],
    ['-5 mod 2', -1],
    ['5 mod -2', 1],
    ['5.5 mod 2', 1.5],
    ['7 div 2', 3.5],
    ['- - 3', 3],
    ['2 - -3', 5],
    ['1+2*3', 7],
    ['(1+2)*3', 9],
    ["name(id('a'))", 'div'],
    ["local-name(id('a'))", 'div'],
    ["namespace-uri(id('a'))", 'http://www.w3.org/1999/xhtml'],
    ["name(id('s')/@*[2])", 'hx-on:click'],
    ["namespace-uri(id('s')/@*[2])", ''],
    ["name(//comment())", ''],
    ['name(/)', ''],
    ['name(//nothing)', ''],
    ["string(id('p3')/@data-n)", '3'],
    ["id('p3')/@data-n * 2", 6],
    ['//li = 3', true],
    ['//li != 3', true],
    ['//li > 3', true],
    ['//li < 1', false],
    ["//li = '2'", true],
    ['//li = true()', true],
    ['//nothing = false()', true],
    ['//nothing != //li', false],
    ['//nothing = //nothing', false],
    ["1 = '1'", true],
    ["'1.0' = 1", true],
    ["'1.0' = '1'", false],
    ["true() = 'x'", true],
    ["'a' < 'b'", false],
    ['//li = //p', false],
    ["//li[1] = id('l1')", true],
    ['//li[1] != //li', true],
    ['//li >= //li', true],
    ['//li > //li', true],
    ['2 > 1 > 0', true],
    ['0 div 0 = 0 div 0', false],
    ['0 div 0 != 0 div 0', true],
    ['-0 = 0', true],
  ]
  for (const [expr, expected] of cases) assert.deepEqual(value(web, expr), expected, expr)
  assert.equal(web.run("document.evaluate('position()', document.body).numberValue"), 1)
  assert.equal(web.run("document.evaluate('string()', document.getElementById('p2')).stringValue"), 'two bold')
  assert.equal(web.run("document.evaluate('number()', document.getElementById('l3')).numberValue"), 3)
  assert.equal(web.run("document.evaluate('string-length()', document.getElementById('p1')).numberValue"), 3)
  assert.equal(web.run("document.evaluate('normalize-space()', document.getElementById('p2')).stringValue"), 'two bold')
  assert.equal(web.run("document.evaluate('name()', document.getElementById('a')).stringValue"), 'div')
  assert.equal(web.run("document.evaluate('local-name(id(\\'s\\')/@*[2])', document).stringValue === document.getElementById('s').attributes[1].localName"), true)
})

test('XPath lang() reads xml:lang up the ancestors', async () => {
  using web = await xpathPage()
  web.run("document.getElementById('a').setAttributeNS('http://www.w3.org/XML/1998/namespace', 'xml:lang', 'en-US')")
  web.run("document.getElementById('list').setAttribute('lang', 'en')")
  assert.equal(value(web, 'lang("en")', "document.getElementById('b1')"), true)
  assert.equal(value(web, 'lang("EN-us")', "document.getElementById('b1')"), true)
  assert.equal(value(web, 'lang("en-u")', "document.getElementById('b1')"), false)
  assert.equal(value(web, 'lang("fr")', "document.getElementById('b1')"), false)
  assert.equal(value(web, 'lang("en")', "document.getElementById('l1')"), false)
  assert.deepEqual(nodes(web, '//p[lang("en")]'), ['p#p1', 'p#p2', 'p#p3'])
})

test('XPath syntax, namespace and type errors are DOMExceptions as in Chrome', async () => {
  using web = await xpathPage()
  for (const expr of ['//p[', 'foo(', '1 +', '@', 'unknown()', 'count()', 'concat("a")', 'child::', 'bogus::p', '"open', '1 ! 2', '//p]', '', '.p', '/ /p', 'p[]']) {
    assert.equal(failure(web, `document.evaluate(${JSON.stringify(expr)}, document)`), 'DOMException:SyntaxError', expr)
    assert.equal(failure(web, `document.createExpression(${JSON.stringify(expr)})`), 'DOMException:SyntaxError', expr)
  }
  assert.equal(failure(web, 'document.evaluate("//h:p", document)'), 'DOMException:NamespaceError')
  assert.equal(failure(web, 'document.createExpression("h:*")'), 'DOMException:NamespaceError')
  assert.equal(failure(web, 'document.evaluate("//h:p", document, () => null)'), 'DOMException:NamespaceError')
  assert.equal(failure(web, 'document.evaluate("count(1)", document)'), 'DOMException:SyntaxError')
  assert.equal(failure(web, 'document.evaluate("\'a\' | \'b\'", document)'), 'DOMException:SyntaxError')
  assert.equal(failure(web, 'document.evaluate("(1)/p", document)'), 'DOMException:SyntaxError')
  assert.equal(web.run('document.evaluate("$x", document).resultType'), 2)
  assert.equal(web.run('document.evaluate("$x", document).stringValue'), '')
  assert.equal(web.run('document.evaluate("count(//li[$x])", document).numberValue'), 0)
  assert.equal(web.run('document.evaluate("true() or $x", document).booleanValue'), true)
  assert.equal(failure(web, 'document.evaluate("$p:x", document)'), 'DOMException:SyntaxError')
  assert.equal(web.run('document.evaluate("$p:x", document, () => "urn:p").stringValue'), '')
  assert.match(web.run<string>('(() => { try { document.evaluate("//p[", document) } catch (e) { return e.message } })()'), /^Failed to execute 'evaluate' on 'Document': The string '\/\/p\[' is not a valid XPath expression\.$/)
})

test('XPath result types convert, and the wrong accessor is a TypeError', async () => {
  using web = await xpathPage()
  assert.deepEqual(web.json(`['count(//p)', 'string(//p)', 'boolean(//p)', '//p'].map((e) => document.evaluate(e, document).resultType)`), [1, 2, 3, 4])
  assert.equal(web.run("document.evaluate('//li', document, null, XPathResult.NUMBER_TYPE).numberValue"), 1)
  assert.equal(web.run("document.evaluate('//li', document, null, XPathResult.STRING_TYPE).stringValue"), '1')
  assert.equal(web.run("document.evaluate('//nothing', document, null, XPathResult.BOOLEAN_TYPE).booleanValue"), false)
  assert.equal(web.run("document.evaluate('12', document, null, XPathResult.STRING_TYPE).stringValue"), '12')
  assert.equal(web.run("document.evaluate('\"x\"', document, null, XPathResult.BOOLEAN_TYPE).booleanValue"), true)
  assert.equal(web.run("document.evaluate('\" 3 \"', document, null, XPathResult.NUMBER_TYPE).numberValue"), 3)
  for (const type of [4, 5, 6, 7, 8, 9]) assert.equal(failure(web, `document.evaluate('1', document, null, ${type})`), 'TypeError:TypeError', String(type))
  assert.equal(web.run('document.evaluate("1", document, null, 10).resultType'), 1)
  assert.equal(web.run('document.evaluate("//li", document, null, 10).resultType'), 4)
  assert.equal(web.run('document.evaluate("//li", document, null, -1).resultType'), 4)
  assert.equal(web.run('document.evaluate("1", document, null, 65537).resultType'), 1)
  assert.equal(web.run("label(document.evaluate('//li', document, null, XPathResult.FIRST_ORDERED_NODE_TYPE).singleNodeValue)"), 'li#l1')
  assert.equal(web.run("label(document.evaluate('//li', document, null, XPathResult.ANY_UNORDERED_NODE_TYPE).singleNodeValue)"), 'li#l1')
  assert.equal(web.run("document.evaluate('//nothing', document, null, XPathResult.FIRST_ORDERED_NODE_TYPE).singleNodeValue"), null)
  assert.equal(web.run("document.evaluate('//li', document, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE).snapshotLength"), 4)
  assert.equal(web.run("label(document.evaluate('//li', document, null, XPathResult.UNORDERED_NODE_SNAPSHOT_TYPE).snapshotItem(2))"), 'li#l3')
  assert.equal(web.run("document.evaluate('//li', document, null, 7).snapshotItem(4)"), null)
  assert.equal(web.run("document.evaluate('//li', document, null, 7).snapshotItem(-1)"), null)
  const wrong: [number, string][] = [
    [1, 'stringValue'], [1, 'booleanValue'], [1, 'singleNodeValue'], [1, 'snapshotLength'], [2, 'numberValue'], [3, 'stringValue'],
    [4, 'snapshotLength'], [4, 'singleNodeValue'], [4, 'numberValue'], [7, 'singleNodeValue'], [9, 'snapshotLength'], [9, 'booleanValue'],
  ]
  for (const [type, key] of wrong) {
    const expr = type <= 3 ? '1' : '//li'
    assert.equal(failure(web, `document.evaluate(${JSON.stringify(expr)}, document, null, ${type}).${key}`), 'TypeError:TypeError', `${type} ${key}`)
  }
  assert.equal(failure(web, "document.evaluate('//li', document, null, 7).iterateNext()"), 'TypeError:TypeError')
  assert.equal(failure(web, "document.evaluate('//li', document, null, 5).snapshotItem(0)"), 'TypeError:TypeError')
  assert.equal(failure(web, "document.evaluate('1', document).iterateNext()"), 'TypeError:TypeError')
  assert.equal(web.run("document.evaluate('1', document).invalidIteratorState"), false)
  assert.equal(web.run('(() => { const old = document.evaluate("1", document); return document.evaluate("2", document, null, 0, old) !== old })()'), true)
  assert.deepEqual(value(web, '//li'), ['li#l1', 'li#l2', 'li#l3', 'li#l4'])
})

test('XPath iterators are invalidated by any document mutation; snapshots are not', async () => {
  using web = await xpathPage()
  const mutations = [
    "document.body.appendChild(document.createElement('i'))",
    "document.getElementById('l4').remove()",
    "document.getElementById('l1').setAttribute('title', 'x')",
    "document.getElementById('l1').removeAttribute('id')",
    "document.getElementById('l2').firstChild.data = 'two'",
    "document.getElementById('l2').textContent = 'zwei'",
    "document.getElementById('l1').setAttribute('style', 'color: red')",
  ]
  for (const mutation of mutations) {
    using fresh = await xpathPage()
    assert.equal(fresh.run(`(() => {
      const it = document.evaluate('//li', document, null, XPathResult.ORDERED_NODE_ITERATOR_TYPE)
      const first = label(it.iterateNext())
      if (it.invalidIteratorState) return 'invalid too early'
      ${mutation}
      if (!it.invalidIteratorState) return 'still valid'
      return first + ' ' + failure(() => it.iterateNext())
    })()`), 'li#l1 DOMException:InvalidStateError', mutation)
  }
  assert.equal(web.run(`(() => {
    const it = document.evaluate('//li', document, null, XPathResult.UNORDERED_NODE_ITERATOR_TYPE)
    const seen = []
    for (let n = it.iterateNext(); n; n = it.iterateNext()) seen.push(label(n))
    return seen.join(',') + ' ' + it.iterateNext() + ' ' + it.invalidIteratorState
  })()`), 'li#l1,li#l2,li#l3,li#l4 null false')
  assert.equal(web.run(`(() => {
    const snap = document.evaluate('//li', document, null, XPathResult.ORDERED_NODE_SNAPSHOT_TYPE)
    const l2 = document.getElementById('l2')
    l2.remove()
    return snap.snapshotLength + ' ' + (snap.snapshotItem(1) === l2) + ' ' + snap.snapshotItem(1).isConnected
  })()`), '4 true false')
  assert.equal(web.run(`(() => {
    const it = document.evaluate('//li', document, null, 4)
    getComputedStyle(document.body).color
    document.head.appendChild(document.createElement('style'))
    const before = it.invalidIteratorState
    const again = document.evaluate('//li', document, null, 4)
    document.getElementById('l1').style.color = 'red'
    document.getElementById('l3').style.cssText = 'display: none'
    document.styleSheets[0].insertRule('li { color: blue }')
    return before + ' ' + again.invalidIteratorState + ' ' + label(again.iterateNext()) + ' ' + document.getElementById('l1').getAttribute('style')
  })()`), 'true false li#l1 color: red;')
})

test('XPath attribute results are the element\'s own Attr nodes, and an Attr can be the context', async () => {
  using web = await xpathPage()
  assert.equal(web.run("document.evaluate('//@data-n', document, null, 9).singleNodeValue === document.getElementById('p3').getAttributeNode('data-n')"), true)
  assert.equal(web.run("document.evaluate('//@data-n', document, null, 7).snapshotItem(0) === document.getElementById('p3').attributes[1]"), true)
  assert.equal(web.run("(() => { const it = document.evaluate('//p/@*', document, null, 5); it.iterateNext(); it.iterateNext(); return it.iterateNext() === document.getElementById('p3').getAttributeNode('id') })()"), true)
  web.run("globalThis.attr = document.getElementById('p3').getAttributeNode('data-n')")
  assert.deepEqual(nodes(web, '..', 'attr'), ['p#p3'])
  assert.deepEqual(nodes(web, '.', 'attr'), ['@data-n'])
  assert.deepEqual(nodes(web, '. | ../@*', 'attr'), ['@id', '@data-n'])
  assert.deepEqual(nodes(web, 'self::node()', 'attr'), ['@data-n'])
  assert.deepEqual(nodes(web, 'self::*', 'attr'), [])
  assert.deepEqual(nodes(web, 'ancestor::*', 'attr'), ['html', 'body', 'div#a', 'p#p3'])
  assert.deepEqual(nodes(web, 'ancestor-or-self::node()[1]', 'attr'), ['@data-n'])
  assert.deepEqual(nodes(web, 'child::node() | attribute::node() | following-sibling::node()', 'attr'), [])
  assert.equal(value(web, 'string()', 'attr'), '3')
  assert.equal(value(web, 'name()', 'attr'), 'data-n')
  assert.deepEqual(nodes(web, '/html', 'attr'), ['html'])
  web.run("globalThis.loose = document.createAttribute('x'); loose.value = 'v'")
  assert.equal(web.run("document.evaluate('.', loose, null, 9).singleNodeValue === loose"), true)
  assert.deepEqual(nodes(web, '..', 'loose'), [])
  assert.deepEqual(nodes(web, '/', 'loose'), [])
  assert.equal(value(web, 'string()', 'loose'), 'v')
})

test('XPath context nodes: text and comments work, fragments and doctypes do not', async () => {
  using web = await xpathPage()
  assert.deepEqual(nodes(web, '..', "document.getElementById('p1').firstChild"), ['p#p1'])
  assert.deepEqual(nodes(web, 'following::text()[1]', "document.getElementById('p1').firstChild"), ['"two "'])
  assert.deepEqual(nodes(web, 'preceding-sibling::*', "document.evaluate('//comment()', document, null, 9).singleNodeValue"), ['p#p1', 'p#p2'])
  assert.equal(failure(web, "document.evaluate('.', document.createDocumentFragment())"), 'DOMException:NotSupportedError')
  assert.equal(failure(web, "document.evaluate('.', document.doctype)"), 'DOMException:NotSupportedError')
  assert.equal(failure(web, "document.evaluate('.', null)"), 'TypeError:TypeError')
  assert.equal(failure(web, "document.evaluate('.', {})"), 'TypeError:TypeError')
  web.run("globalThis.loose = document.createElement('div'); loose.innerHTML = '<p id=\"q\"><b>x</b></p><p>y</p>'")
  assert.deepEqual(nodes(web, '//p', 'loose.querySelector("b")'), ['p#q', 'p'])
  assert.deepEqual(nodes(web, '/', 'loose.querySelector("b")'), ['div'])
  assert.deepEqual(nodes(web, '//b/ancestor::node()', 'loose'), ['div', 'p#q'])
  assert.deepEqual(nodes(web, '//p[2] | //b', 'loose'), ['b', 'p'])
})

test('XPath namespace resolvers: functions, objects, nodes; prefixes resolve when the expression is made', async () => {
  using web = await xpathPage(`<!doctype html><html><body><p id="h">h</p><svg id="s" xmlns="http://www.w3.org/2000/svg"><circle id="c"/><g><rect id="r"/></g></svg></body></html>`)
  web.run("globalThis.NS = { s: 'http://www.w3.org/2000/svg', h: 'http://www.w3.org/1999/xhtml' }")
  assert.deepEqual(nodes(web, '//svg'), [])
  assert.deepEqual(nodes(web, '//circle'), [])
  assert.deepEqual(nodes(web, '//*[local-name() = "circle"]'), ['circle#c'])
  assert.deepEqual(web.json("nodes('//s:svg//s:*', document, (p) => NS[p] ?? null)"), ['circle#c', 'g', 'rect#r'])
  assert.deepEqual(web.json("nodes('//s:rect', document, { lookupNamespaceURI: (p) => NS[p] })"), ['rect#r'])
  assert.deepEqual(web.json("nodes('//h:p', document, (p) => NS[p])"), ['p#h'])
  assert.deepEqual(web.json("nodes('//h:P', document, (p) => NS[p])"), ['p#h'])
  assert.deepEqual(web.json("nodes('//s:*[1]', document, (p) => NS[p])"), ['svg#s', 'circle#c', 'rect#r'])
  web.run("document.getElementById('s').setAttributeNS('http://www.w3.org/2000/xmlns/', 'xmlns:q', 'urn:q')")
  web.run("document.getElementById('r').setAttributeNS('urn:q', 'q:k', 'v')")
  assert.deepEqual(web.json("nodes('//*[local-name() = \"rect\"]/@q:k', document, document.createNSResolver(document.getElementById('r')))"), ['@q:k'])
  assert.deepEqual(web.json("nodes('//@q:*', document, (p) => 'urn:q')"), ['@q:k'])
  assert.deepEqual(web.json("nodes('//s:svg/@*', document, (p) => NS[p])"), ['@id'])
  assert.equal(web.run("value('namespace-uri(//@*[local-name() = \"k\"])')"), 'urn:q')
  assert.equal(web.run("value('name(//@*[local-name() = \"k\"])')"), 'q:k')
  assert.equal(web.run("value('name(//*[local-name() = \"rect\"])')"), 'rect')
  assert.equal(web.run("(() => { const calls = []; const e = document.createExpression('//s:circle | //s:rect', (p) => { calls.push(p); return NS[p] }); const n = e.evaluate(document, 7).snapshotLength; e.evaluate(document, 7); return calls.join() + ' ' + n })()"), 's,s 2')
  assert.equal(failure(web, "document.evaluate('//x:a', document, () => { throw new RangeError('mine') })"), 'DOMException:NamespaceError')
  assert.deepEqual(web.host.errors.map((e) => (e as Error).message), ['mine'])
  assert.equal(failure(web, "document.evaluate('//x:a', document, { lookupNamespaceURI() { throw new RangeError('again') } })"), 'DOMException:NamespaceError')
  assert.equal(failure(web, "document.evaluate('//x:a', document, {})"), 'DOMException:NamespaceError')
  assert.equal(failure(web, "document.evaluate('//x:a', document, { lookupNamespaceURI: 5 })"), 'DOMException:NamespaceError')
  assert.equal(web.host.errors.length, 2)
  assert.equal(web.run("document.evaluate('count(//x:p)', document, () => '').numberValue"), 0)
  assert.equal(failure(web, "document.evaluate('count(//x:p)', document, () => undefined)"), 'DOMException:NamespaceError')
  assert.equal(failure(web, "document.evaluate('//x:a', document, 'nope')"), 'TypeError:TypeError')
  assert.equal(failure(web, "document.evaluate('count(//p)', document, 'nope')"), 'TypeError:TypeError')
})

test('XPath in HTML documents: HTML elements match case-insensitively, other namespaces exactly', async () => {
  using web = await xpathPage()
  assert.deepEqual(nodes(web, '/HTML/BODY'), ['body'])
  assert.deepEqual(nodes(web, '//Li[@ID = "l2"]'), ['li#l2'])
  assert.deepEqual(nodes(web, '//*[@Data-N]'), ['p#p3'])
  web.run(`
    const upper = document.createElementNS('http://www.w3.org/1999/xhtml', 'DIV'); upper.id = 'up'; document.body.appendChild(upper)
    const plain = document.createElementNS(null, 'div'); plain.id = 'plain'; document.body.appendChild(plain)
    const foreign = document.createElementNS('urn:x', 'Li'); foreign.id = 'foreign'; document.body.appendChild(foreign)
  `)
  assert.deepEqual(nodes(web, '//div'), ['div#a', 'DIV#up'])
  assert.deepEqual(nodes(web, '//body/div'), ['div#a', 'DIV#up'])
  assert.deepEqual(nodes(web, '//body/DIV'), ['div#a', 'DIV#up'])
  assert.deepEqual(nodes(web, '//li'), ['li#l1', 'li#l2', 'li#l3', 'li#l4'])
  assert.deepEqual(web.json("nodes('//x:Li', document, () => 'urn:x')"), ['Li#foreign'])
  assert.deepEqual(web.json("nodes('//x:li', document, () => 'urn:x')"), [])
  assert.equal(value(web, 'count(//*[local-name() = "div"])'), 2)
  assert.equal(value(web, 'count(//*[translate(local-name(), "DIV", "div") = "div"])'), 3)
})

test('XPath in XML documents is case-sensitive and unprefixed names mean no namespace', async () => {
  using web = await xpathPage()
  web.run(`globalThis.xml = new DOMParser().parseFromString('<?xml-stylesheet href="a.css"?><root xmlns:p="urn:p"><Item n="1">a</Item><item n="2">b</item><p:item n="3"/><?pi data?><!--c--><box xmlns="urn:d"><in/></box></root>', 'application/xml')`)
  assert.deepEqual(nodes(web, '//item', 'xml'), ['item'])
  assert.deepEqual(nodes(web, '//Item', 'xml'), ['Item'])
  assert.deepEqual(nodes(web, '//ITEM', 'xml'), [])
  assert.deepEqual(nodes(web, '//box', 'xml'), [])
  assert.deepEqual(web.json("nodes('//d:box/d:in', xml, (p) => p === 'd' ? 'urn:d' : null)"), ['in'])
  assert.deepEqual(web.json("nodes('//q:item/@n', xml, (p) => 'urn:p')"), ['@n'])
  assert.deepEqual(nodes(web, '//item/text()', 'xml'), ['"b"'])
  assert.deepEqual(nodes(web, '/processing-instruction()', 'xml'), ['<?xml-stylesheet?>'])
  assert.deepEqual(nodes(web, "//processing-instruction('pi')", 'xml'), ['<?pi?>'])
  assert.deepEqual(nodes(web, "//processing-instruction('nope')", 'xml'), [])
  assert.equal(value(web, 'name(//processing-instruction())', 'xml'), 'xml-stylesheet')
  assert.equal(value(web, 'string(//processing-instruction("pi"))', 'xml'), 'data')
  assert.equal(value(web, 'name(/root/*[3])', 'xml'), 'p:item')
  assert.equal(value(web, 'local-name(/root/*[3])', 'xml'), 'item')
  assert.equal(value(web, 'namespace-uri(/root/*[3])', 'xml'), 'urn:p')
  assert.equal(value(web, 'string(/)', 'xml'), 'ab')
  assert.equal(value(web, 'sum(//@n)', 'xml'), 6)
  assert.deepEqual(nodes(web, '/root/node()', 'xml'), ['Item', 'item', 'item', '<?pi?>', '<!--c-->', 'box'])
})

const HTMX = './/*[@*[ starts-with(name(), "hx-on:") or starts-with(name(), "data-hx-on:") or starts-with(name(), "hx-on-") or starts-with(name(), "data-hx-on-") ]]'

test('the HTMX 2 hx-on scan finds elements by colon-named attributes', async () => {
  using web = await xpathPage()
  web.run(`
    const made = document.createElement('button'); made.id = 'made'; made.setAttribute('hx-on:click', 'x()'); document.getElementById('a').appendChild(made)
    const dashed = document.createElement('i'); dashed.id = 'dashed'; dashed.setAttribute('hx-on--after-request', 'y()'); document.getElementById('sp').appendChild(dashed)
    const data = document.createElement('i'); data.id = 'data'; data.setAttribute('data-hx-on-click', 'z()'); document.body.appendChild(data)
    const off = document.createElement('i'); off.id = 'off'; off.setAttribute('hx-get', '/x'); document.body.appendChild(off)
  `)
  assert.equal(web.run(`(() => {
    const elements = []
    const iter = document.evaluate(${JSON.stringify(HTMX)}, document.body)
    let node
    while (node = iter.iterateNext()) elements.push(label(node))
    return elements.join(',')
  })()`), 'button#made,section#s,i#dashed,i#data')
  assert.deepEqual(nodes(web, HTMX, "document.getElementById('a')"), ['button#made'])
  assert.deepEqual(nodes(web, HTMX, "document.getElementById('list')"), [])
  assert.deepEqual(nodes(web, '//@*[starts-with(name(), "hx-on:")]'), ['@hx-on:click', '@hx-on:click'])
})

test('XPath over a 10k-element tree stays near querySelectorAll and makes bulk native calls', async () => {
  using web = await xpathPage('<!doctype html><html><body><main id="root"></main></body></html>')
  web.run(`
    let html = ''
    for (let i = 0; i < 1000; i++) {
      html += '<section class="s"><h2>t</h2><div><p>a</p><em>e</em><p data-k="' + i + '">b</p></div><ul><li>1</li><li>2</li><li' + (i % 50 === 0 ? ' hx-on:click="go()"' : '') + '>3</li></ul></section>'
    }
    document.getElementById('root').innerHTML = html
  `)
  assert.equal(web.run('document.getElementsByTagName("*").length'), 10004)
  const time = (code: string, runs = 5) => web.run<number>(`(() => {
    ${code}
    const t0 = performance.now()
    for (let i = 0; i < ${runs}; i++) { ${code} }
    return (performance.now() - t0) / ${runs}
  })()`)
  const qsa = time("document.querySelectorAll('[data-k]').length")
  const all = time("document.querySelectorAll('*').length")
  const xp = time("document.evaluate('//*[@data-k]', document, null, 7).snapshotLength")
  const named = time("document.evaluate('//p', document, null, 7).snapshotLength")
  const htmx = time(`{ const it = document.evaluate(${JSON.stringify(HTMX)}, document.body); while (it.iterateNext()); }`)
  console.log(`xpath 10k: querySelectorAll('[data-k]') ${qsa.toFixed(2)} ms, querySelectorAll('*') ${all.toFixed(2)} ms, //*[@data-k] ${xp.toFixed(2)} ms, //p ${named.toFixed(2)} ms, htmx scan ${htmx.toFixed(2)} ms`)
  assert.equal(web.run("document.evaluate('//*[@data-k]', document, null, 7).snapshotLength"), 1000)
  assert.equal(web.run(`document.evaluate(${JSON.stringify(HTMX)}, document.body, null, 7).snapshotLength`), 20)
  assert.ok(xp < Math.max(qsa, all) * 25 + 50, `//*[@data-k] ${xp} ms vs querySelectorAll ${qsa} ms`)
  const calls = callsOf(web, `document.evaluate(${JSON.stringify(HTMX)}, document.body, null, 6)`)
  assert.equal(calls.get('querySelectorAll'), 1)
  assert.ok((calls.get('attributesNS') ?? 0) <= 10004, `attributesNS ${calls.get('attributesNS')}`)
  for (const name of ['nodeType', 'namespace', 'parent', 'childNodes', 'ancestors', 'compareDocumentPosition']) assert.ok((calls.get(name) ?? 0) <= 2, `${name} ${calls.get(name)}`)
  const byName = callsOf(web, "document.evaluate('//p', document, null, 6)")
  assert.equal(byName.get('getElementsByTagNameNS'), 1)
  assert.ok((byName.get('localName') ?? 0) === 0, `localName ${byName.get('localName')}`)
})
