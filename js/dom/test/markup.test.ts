import assert from 'node:assert/strict'
import { test } from 'node:test'
import { createWeb, page } from './harness.ts'

test('innerHTML / outerHTML / insertAdjacentHTML / template round trips', async () => {
  using web = await page('<!doctype html><html><body><div id="box"></div></body></html>')
  const result = web.json(`(() => {
    const box = document.getElementById('box')
    const html = '<p class="a">x <b>y</b></p><!--c--><svg viewBox="0 0 1 1"><path d="M0 0"></path></svg>'
    box.innerHTML = html
    const round = box.innerHTML === html
    const svg = box.querySelector('svg')
    const kinds = [...box.childNodes].map((n) => n.nodeType)
    box.querySelector('p').outerHTML = '<h2 id="h">t</h2>'
    box.insertAdjacentHTML('afterbegin', '<span id="first"></span>')
    box.insertAdjacentHTML('beforeend', '<span id="last"></span>')
    box.firstElementChild.insertAdjacentHTML('afterend', '<em>e</em>')
    const order = [...box.children].map((e) => e.localName)
    const template = document.createElement('template')
    template.innerHTML = '<li>1</li><li>2</li>'
    const fromTemplate = template.content.childNodes.length
    const clone = template.content.cloneNode(true)
    const h = (s) => { const t = document.createElement('template'); t.innerHTML = s; return t.content.firstElementChild }
    const made = h('<div class="card"><i>k</i></div>')
    return { round, svgNs: svg.namespaceURI, svgClass: svg instanceof SVGSVGElement, path: svg.firstChild instanceof SVGPathElement, kinds, order, fromTemplate, cloned: clone.childNodes.length, inBox: box.contains(svg), made: made.outerHTML, isElement: made instanceof HTMLDivElement, text: box.textContent }
  })()`)
  assert.deepEqual(result, {
    round: true, svgNs: 'http://www.w3.org/2000/svg', svgClass: true, path: true, kinds: [1, 8, 1], order: ['span', 'em', 'h2', 'svg', 'span'],
    fromTemplate: 2, cloned: 2, inBox: true, made: '<div class="card"><i>k</i></div>', isElement: true, text: 'et',
  })
})

test('a DOMTokenList has its tokens as indexed properties and iterates over them', async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  const result = web.json(`(() => {
    const s = document.createElement('span')
    s.className = 'a b c'
    const list = s.classList
    const indexed = [[...list], Array.from(list), list[1], list[3] ?? 'none', 1 in list, 3 in list, Object.keys(list)]
    const read = [...indexed, [...list.values()], [...list.keys()], [...list.entries()]]
    while (list.length > 0) list.remove(list[0])
    list.add('dialog')
    return [read, s.className, list[0], list.item(0), list instanceof DOMTokenList, Object.prototype.toString.call(list), list.contains('dialog')]
  })()`)
  assert.deepEqual(result, [
    [['a', 'b', 'c'], ['a', 'b', 'c'], 'b', 'none', true, false, ['0', '1', '2'], ['a', 'b', 'c'], [0, 1, 2], [[0, 'a'], [1, 'b'], [2, 'c']]],
    'dialog', 'dialog', 'dialog', true, '[object DOMTokenList]', true,
  ])
})

test('classList, dataset, style, attributes, reflection', async () => {
  using web = await page('<!doctype html><html><body><div id="d" class="a b" data-user-id="7" style="width: min(860px, 60%); color: red"></div><a id="a" href="/x?y=1#z">l</a></body></html>')
  const result = web.json(`(() => {
    const d = document.getElementById('d')
    d.classList.add('c'); d.classList.remove('a'); d.classList.toggle('b'); const t = d.classList.toggle('z', true)
    const cls = d.className
    d.dataset.fooBar = 'baz'
    const data = { ...d.dataset }
    delete d.dataset.userId
    d.style.zIndex = 3
    d.style.setProperty('--accent', 'blue')
    d.style.removeProperty('color')
    const style = d.getAttribute('style')
    const a = document.getElementById('a')
    d.hidden = true; d.title = 'tt'; d.tabIndex = 2
    const attrs = [...d.attributes].map((x) => x.name)
    return { t, cls, data, has: d.hasAttribute('data-user-id'), style, width: d.style.width, accent: d.style.getPropertyValue('--accent'), href: a.href, hash: a.hash, pathname: a.pathname, hidden: d.hidden, attrs, tabIndex: d.tabIndex, aTab: a.tabIndex, divTab: document.body.tabIndex }
  })()`)
  assert.deepEqual(result, {
    t: true, cls: 'c z', data: { userId: '7', fooBar: 'baz' }, has: false,
    style: 'width: min(860px, 60%); z-index: 3; --accent: blue;', width: 'min(860px, 60%)', accent: 'blue',
    href: 'http://acde.local/x?y=1#z', hash: '#z', pathname: '/x', hidden: true,
    attrs: ['id', 'class', 'style', 'data-foo-bar', 'hidden', 'title', 'tabindex'], tabIndex: 2, aTab: 0, divTab: -1,
  })
})

test('element.attributes is live: emptying it with removeAttributeNode(attributes[0]), as React does for <body>', async () => {
  using web = await page('<!doctype html><html><body class="a" data-x="1" lang="en"><div id="d"></div></body></html>')
  const result = web.json(`(() => {
    const body = document.body
    const attributes = body.attributes
    const removed = []
    while (attributes.length) removed.push(body.removeAttributeNode(attributes[0]).name)
    const d = document.getElementById('d')
    const map = d.attributes
    d.setAttribute('title', 't')
    d.setAttributeNS('urn:x', 'x:k', 'v')
    const added = [map.length, map[1].name, map[2].name]
    d.removeAttribute('id')
    return { removed, left: attributes.length, gone: attributes[0] ?? null, added, after: [map.length, map[0].name, map[2] ?? null] }
  })()`)
  assert.deepEqual(result, { removed: ['class', 'data-x', 'lang'], left: 0, gone: null, added: [3, 'title', 'x:k'], after: [2, 'title', null] })
})

test('nodeName and nodeType live on Node.prototype only, and read right for every kind of node, as DOMPurify reads them', async () => {
  using web = await page('<!doctype html><html><body><svg id="s"></svg><!--c--></body></html>')
  const result = web.json(`(() => {
    const own = (name) => Object.getOwnPropertyNames(Element.prototype).includes(name) || Object.getOwnPropertyNames(Text.prototype).includes(name)
    const name = Object.getOwnPropertyDescriptor(Node.prototype, 'nodeName').get
    const type = Object.getOwnPropertyDescriptor(Node.prototype, 'nodeType').get
    const svg = document.getElementById('s')
    const style = svg.appendChild(document.createElementNS('http://www.w3.org/2000/svg', 'style'))
    const fragment = document.createDocumentFragment()
    const pi = document.createProcessingInstruction('xml-stylesheet', 'x')
    const shadow = document.createElement('div').attachShadow({ mode: 'open' })
    const nodes = [svg, style, document.createTextNode('t'), document.body.lastChild, document, document.doctype, fragment, pi, shadow]
    return { own: [own('nodeName'), own('nodeType')], read: nodes.map((n) => [name.call(n), type.call(n)]) }
  })()`)
  assert.deepEqual(result, {
    own: [false, false],
    read: [
      ['svg', 1], ['style', 1], ['#text', 3], ['#comment', 8], ['#document', 9], ['html', 10],
      ['#document-fragment', 11], ['xml-stylesheet', 7], ['#document-fragment', 11],
    ],
  })
})

test('headingOffset and headingReset reflect their attributes; headingOffset is clamped to 0..8', async () => {
  using web = await page('<!doctype html><html><body><h1 id="h"></h1></body></html>')
  const got = web.json<unknown[]>(`(() => {
    const h = document.getElementById('h')
    const out = [h.headingOffset, h.headingReset]
    h.headingOffset = 3; out.push(h.getAttribute('headingoffset'), h.headingOffset)
    h.setAttribute('headingoffset', '20'); out.push(h.headingOffset)
    h.setAttribute('headingoffset', '-3'); out.push(h.headingOffset)
    h.setAttribute('headingoffset', 'x'); out.push(h.headingOffset)
    h.headingReset = true; out.push(h.getAttribute('headingreset'), h.headingReset)
    h.headingReset = false; out.push(h.hasAttribute('headingreset'))
    return out
  })()`)
  assert.deepEqual(got, [0, false, '3', 3, 8, 0, 0, '', true, false])
})

test('tree operations: before/after/replaceWith, cloneNode, contains, compareDocumentPosition, normalize, live lists', async () => {
  using web = await page('<!doctype html><html><body><ol id="o"><li id="one">1</li><li id="two">2</li></ol></body></html>')
  const result = web.json(`(() => {
    const o = document.getElementById('o'), one = document.getElementById('one'), two = document.getElementById('two')
    const kids = o.children, nodes = o.childNodes
    const before = kids.length
    one.after('a', document.createElement('br'))
    two.before(document.createTextNode('b'))
    two.replaceWith(Object.assign(document.createElement('li'), { id: 'three' }))
    const ids = [...o.children].map((e) => e.id || e.localName)
    const live = [kids.length, nodes.length, kids[0] === one, nodes[1].nodeType]
    const copy = o.cloneNode(true)
    const deepCopy = copy.outerHTML === o.outerHTML && copy !== o && !copy.isConnected
    const pos = one.compareDocumentPosition(document.getElementById('three'))
    const p = document.createElement('p'); p.append('x', 'y', ''); p.normalize()
    return { before, ids, live, deepCopy, contains: o.contains(one) && !one.contains(o), pos, normalized: p.childNodes.length, text: p.textContent, root: one.getRootNode() === document, detachedRoot: p.firstChild.getRootNode() === p }
  })()`)
  assert.deepEqual(result, { before: 2, ids: ['one', 'br', 'three'], live: [3, 5, true, 3], deepCopy: true, contains: true, pos: 4, normalized: 1, text: 'xy', root: true, detachedRoot: true })
  const error = web.json(`(() => { try { document.body.appendChild(document.documentElement) } catch (e) { return [e instanceof DOMException, e.name] } })()`)
  assert.deepEqual(error, [true, 'HierarchyRequestError'])
  const syntax = web.json(`(() => { try { document.querySelector('a[') } catch (e) { return [e instanceof DOMException, e.name] } })()`)
  assert.deepEqual(syntax, [true, 'SyntaxError'])
})

test('DOMParser and createHTMLDocument give inert documents; XMLSerializer', async () => {
  using web = await page()
  const result = web.json(`(() => {
    const doc = new DOMParser().parseFromString('<p id="x">hi <img src=x onerror="window.pwned = 1"></p>', 'text/html')
    const p = doc.getElementById('x')
    const imp = document.implementation.createHTMLDocument('t')
    const it = document.createNodeIterator(doc.body, NodeFilter.SHOW_ELEMENT | NodeFilter.SHOW_TEXT)
    const seen = []
    for (let n = it.nextNode(); n; n = it.nextNode()) seen.push(n.nodeName)
    const imported = document.importNode(p, true)
    document.body.appendChild(imported)
    return { text: p.textContent, inBody: p.parentNode === doc.body, title: imp.title, bodyKids: imp.body.childNodes.length, seen, imported: document.body.innerHTML, svg: new XMLSerializer().serializeToString(Object.assign(document.createElementNS('http://www.w3.org/2000/svg', 'svg'))), docType: doc.nodeType, connected: p.isConnected }
  })()`)
  assert.deepEqual(result, { text: 'hi ', inBody: true, title: 't', bodyKids: 0, seen: ['BODY', 'P', '#text', 'IMG'], imported: '<p id="x">hi <img src="x" onerror="window.pwned = 1"></p>', svg: '<svg xmlns="http://www.w3.org/2000/svg"/>', docType: 9, connected: false })
})

test('a page served with an XML MIME type is an XML document; text/html and parameters stay HTML', async () => {
  const xhtml = '<html xmlns="http://www.w3.org/1999/xhtml"><body><div Data-X="1"></div></body></html>'
  const read = (web: ReturnType<typeof createWeb>) =>
    web.json(`(() => {
      const div = document.querySelector('div')
      const made = document.createElement('Span')
      return { type: document.contentType, tag: div.tagName, made: made.tagName, ns: made.namespaceURI, attr: div.getAttribute('data-x') }
    })()`)
  {
    using web = createWeb()
    await web.internals.loadPage(xhtml, 'Application/XHTML+XML; charset=utf-8')
    assert.deepEqual(read(web), { type: 'application/xhtml+xml', tag: 'div', made: 'Span', ns: 'http://www.w3.org/1999/xhtml', attr: null })
  }
  {
    using web = createWeb()
    await web.internals.loadPage('<!doctype html><div Data-X="1"></div>', 'text/html; charset=utf-8')
    assert.deepEqual(read(web), { type: 'text/html', tag: 'DIV', made: 'SPAN', ns: 'http://www.w3.org/1999/xhtml', attr: '1' })
  }
})

test('scripts a page inserts run, also while it is loading; parsed and innerHTML scripts run once or not at all', async () => {
  using web = createWeb()
  web.host.assets.set('/dyn.js', "log.push('dyn src')")
  web.host.assets.set('/late.js', "log.push('late src')")
  await web.internals.loadPage(`<!doctype html><html><head><script>window.log = ['parsed']</script></head><body><script>
    const add = (src, text) => {
      const s = document.createElement('script')
      if (src) s.src = src; else s.textContent = text
      s.onload = () => log.push('load ' + src)
      document.body.append(s)
    }
    add(null, "log.push('dyn inline')")
    add('/dyn.js')
    document.body.insertAdjacentHTML('beforeend', '<script>log.push("innerHTML")<\\/script>')
    document.body.append(document.querySelector('script'))
    log.push('end of parsed')
  </script></body></html>`)
  await web.wait(5)
  web.run(`add('/late.js'); add(null, "log.push('late inline')")`)
  await web.wait(5)
  assert.deepEqual(web.json('log'), ['parsed', 'dyn inline', 'end of parsed', 'dyn src', 'load /dyn.js', 'late inline', 'late src', 'load /late.js'])
})

test('document.currentScript is the running script, and the outer one again after a script it inserts has run', async () => {
  using web = createWeb()
  web.host.assets.set('/a.js', "log.push('a ' + document.currentScript.getAttribute('src'))")
  await web.internals.loadPage(`<!doctype html><html><head><script id="first">
    window.log = ['first ' + document.currentScript.id]
    const inner = document.createElement('script')
    inner.textContent = "log.push('inner ' + (document.currentScript === document.scripts[document.scripts.length - 1]))"
    document.head.append(inner)
    log.push('back to ' + document.currentScript.id)
  </script><script src="/a.js"></script></head><body></body></html>`)
  await web.wait(5)
  assert.deepEqual(web.json('[...log, document.currentScript]'), ['first first', 'inner true', 'back to first', 'a /a.js', null])
})
