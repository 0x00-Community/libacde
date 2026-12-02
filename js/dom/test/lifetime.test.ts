import assert from 'node:assert/strict'
import { test } from 'node:test'
import { callsOf, page, type Web } from './harness.ts'

async function collect(web: Web): Promise<void> {
  for (let i = 0; i < 3; i++) {
    web.host.gc()
    await web.wait(5)
  }
}

test('one wrapper per node; expandos and listeners of connected nodes survive GC', { skip: typeof globalThis.gc !== 'function' && 'needs --expose-gc' }, async () => {
  using web = await page('<!doctype html><html><body><div id="keep"><span>x</span></div></body></html>')
  web.run(`
    const keep = document.getElementById('keep')
    keep.__reactFiber$abc = { tag: 5 }
    keep.firstChild.custom = 'span expando'
    keep.addEventListener('ping', () => { globalThis.pinged = (globalThis.pinged || 0) + 1 })
    const made = document.createElement('p')
    made.mark = 'made'
    keep.appendChild(made)
  `)
  await collect(web)
  assert.equal(web.run('document.getElementById("keep").__reactFiber$abc.tag'), 5)
  assert.equal(web.run('document.querySelector("#keep span").custom'), 'span expando')
  assert.equal(web.run('document.querySelector("#keep p").mark'), 'made')
  assert.equal(web.run('document.getElementById("keep") === document.body.firstChild'), true)
  web.run('document.querySelector("#keep span").dispatchEvent(new Event("ping", { bubbles: true }))')
  assert.equal(web.run('pinged'), 1)
})

test('detached wrappers nobody holds are collected and their nodes freed; held ones stay', { skip: typeof globalThis.gc !== 'function' && 'needs --expose-gc' }, async () => {
  using web = await page('<!doctype html><html><body><ul id="list"></ul></body></html>')
  const before = web.internals.stats()
  web.run(`
    for (let i = 0; i < 500; i++) { const d = document.createElement('div'); d.textContent = 'x' + i }
    globalThis.held = document.createElement('section')
    held.expando = 'still here'
    held.appendChild(document.createElement('i'))
    const list = document.getElementById('list')
    for (let i = 0; i < 50; i++) list.appendChild(document.createElement('li'))
    list.replaceChildren()
  `)
  web.endTask()
  const freedBefore = web.dom.freed.size
  await collect(web)
  const after = web.internals.stats()
  assert.ok(web.dom.freed.size - freedBefore >= 500, `freed ${web.dom.freed.size - freedBefore}`)
  assert.ok(after.weak < 60, `weak wrappers left: ${after.weak}`)
  assert.ok(after.strong <= before.strong + 2, `strong ${before.strong} → ${after.strong}`)
  assert.equal(web.run('held.expando'), 'still here')
  assert.equal(web.run('held.firstChild.localName'), 'i')
  web.run('document.body.appendChild(held)')
  assert.equal(web.run('document.querySelector("section i") === held.firstChild'), true)
})

test('a detached image nobody holds lives until its load event fires', { skip: typeof globalThis.gc !== 'function' && 'needs --expose-gc' }, async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  const id = web.internals.idOf(web.run(`globalThis.log = []
    ;(() => {
      const img = new Image()
      img.addEventListener('load', () => log.push('load ' + img.naturalWidth))
      img.src = '/held.png'
      return img
    })()`))
  web.endTask()
  await collect(web)
  assert.equal(web.dom.freed.has(id), false)
  web.dom._imageDone(id, [16, 8, 1])
  web.frame()
  assert.deepEqual(web.json('log'), ['load 16'])
  await collect(web)
  assert.equal(web.dom.freed.has(id), true, 'released once the load is delivered')
})

test('moving between connected and detached keeps the same wrapper', async () => {
  using web = await page('<!doctype html><html><body><div id="a"><b id="b">b</b></div></body></html>')
  const same = web.run(`(() => {
    const b = document.getElementById('b')
    b.tag = 1
    const parent = b.parentNode
    b.remove()
    const detached = !b.isConnected
    const box = document.createElement('div')
    box.appendChild(b)
    document.body.appendChild(box)
    return detached && b.isConnected && document.getElementById('b') === b && b.tag === 1 && parent.id === 'a'
  })()`)
  assert.equal(same, true)
})

const needsGc = { skip: typeof globalThis.gc !== 'function' && 'needs --expose-gc' }

test('a listener on an inner node of a detached tree survives GC while the tree is held', needsGc, async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  web.run(`
    globalThis.clicks = []
    globalThis.panel = (() => {
      const panel = document.createElement('div')
      const form = panel.appendChild(document.createElement('form'))
      const button = form.appendChild(document.createElement('button'))
      button.id = 'create'
      button.addEventListener('click', () => clicks.push('create'))
      const back = document.createElement('a')
      back.id = 'back'
      back.onclick = () => clicks.push('back')
      form.appendChild(back)
      return panel
    })()
  `)
  web.endTask()
  await collect(web)
  web.run('document.body.appendChild(panel)')
  web.run('document.getElementById("create").click(); document.getElementById("back").click()')
  assert.deepEqual(web.json('clicks'), ['create', 'back'])
})

test('expandos and identity of inner nodes of a held detached tree survive GC', needsGc, async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  web.run(`
    globalThis.leaf = null
    globalThis.held = (() => {
      const root = document.createElement('section')
      root.innerHTML = '<div><p><b>deep</b></p></div>'
      const b = root.querySelector('b')
      b.expando = { tag: 7 }
      globalThis.marks = new WeakMap([[b, 'weakmap value']])
      root.firstChild.firstChild.mark = 'p'
      return root.firstChild
    })()
  `)
  web.endTask()
  await collect(web)
  assert.equal(web.run('held.querySelector("b").expando.tag'), 7)
  assert.equal(web.run('marks.get(held.querySelector("b"))'), 'weakmap value')
  assert.equal(web.run('held.firstChild.mark'), 'p')
  assert.equal(web.run('held.parentNode.localName'), 'section')
})

test('holding a node of a detached tree whose root has no wrapper keeps its siblings\' listeners', needsGc, async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  web.run(`
    globalThis.hits = 0
    globalThis.keep = (() => {
      const frag = document.createRange().createContextualFragment('<ul><li>a</li><li>b</li></ul>')
      const ul = frag.firstChild
      ul.lastChild.addEventListener('ping', () => hits++)
      return ul.firstChild
    })()
  `)
  web.endTask()
  await collect(web)
  web.run('document.body.appendChild(keep.parentNode)')
  web.run('document.querySelector("li:last-child").dispatchEvent(new Event("ping"))')
  assert.equal(web.run('hits'), 1)
})

test('a subtree removed from a held detached tree is collected on its own', needsGc, async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  web.run(`(() => {
    globalThis.kept = document.createElement('div')
    const gone = kept.appendChild(document.createElement('section'))
    const inner = gone.appendChild(document.createElement('span'))
    inner.addEventListener('x', () => {})
    globalThis.innerRef = new WeakRef(inner)
    gone.remove()
  })()`)
  web.endTask()
  await collect(web)
  web.endTask()
  await collect(web)
  assert.equal(web.run('innerRef.deref()'), undefined)
  assert.equal(web.run('kept.firstChild'), null)
})

test('a detached tree nobody holds is collected whole, listeners and all, and its nodes freed', needsGc, async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  const freedBefore = web.dom.freed.size
  web.run(`
    globalThis.refs = []
    for (let i = 0; i < 50; i++) {
      const root = document.createElement('div')
      const a = root.appendChild(document.createElement('a'))
      a.addEventListener('click', () => {})
      a.expando = i
      const b = a.appendChild(document.createElement('b'))
      b.appendChild(document.createTextNode('t'))
      refs.push(new WeakRef(root), new WeakRef(b))
    }
  `)
  web.endTask()
  await collect(web)
  web.endTask()
  await collect(web)
  assert.equal(web.run('refs.filter((r) => r.deref()).length'), 0)
  assert.ok(web.dom.freed.size - freedBefore >= 200, `freed ${web.dom.freed.size - freedBefore}`)
  assert.ok(web.internals.stats().weak < 10, `weak wrappers left: ${web.internals.stats().weak}`)
})

test('a subtree removed from the document and held keeps its inner listeners through GC', needsGc, async () => {
  using web = await page('<!doctype html><html><body><div id="box"><p><button id="go">go</button></p></div></body></html>')
  web.run(`
    globalThis.went = 0
    document.getElementById('go').addEventListener('click', () => went++)
    document.getElementById('go').mark = 'kept'
    globalThis.box = document.getElementById('box')
    box.remove()
  `)
  web.endTask()
  await collect(web)
  web.run('document.body.appendChild(box); document.getElementById("go").click()')
  assert.equal(web.run('went'), 1)
  assert.equal(web.run('document.getElementById("go").mark'), 'kept')
})

test('children a detached parent drops by textContent, innerHTML or replaceChildren go their own way', needsGc, async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  web.run(`
    globalThis.refs = {}
    globalThis.kept = {}
    for (const way of ['textContent', 'innerHTML', 'replaceChildren']) {
      const parent = document.createElement('div')
      const held = parent.appendChild(document.createElement('section'))
      held.appendChild(document.createElement('i')).mark = way + ' held'
      const dropped = parent.appendChild(document.createElement('aside'))
      const inner = dropped.appendChild(document.createElement('b'))
      inner.mark = way + ' dropped'
      refs[way] = new WeakRef(inner)
      if (way === 'textContent') parent.textContent = 'x'
      else if (way === 'innerHTML') parent.innerHTML = '<u>new</u>'
      else parent.replaceChildren(document.createElement('u'))
      kept[way] = { parent, held }
    }
  `)
  web.endTask()
  await collect(web)
  web.endTask()
  await collect(web)
  for (const way of ['textContent', 'innerHTML', 'replaceChildren']) {
    assert.equal(web.run(`refs.${way}.deref()`), undefined, `${way}: the dropped child's subtree is collected`)
    assert.equal(web.run(`kept.${way}.held.firstChild.mark`), `${way} held`, `${way}: the held child keeps its subtree`)
    assert.equal(web.run(`kept.${way}.held.parentNode`), null)
  }
})

test('nodes a fragment hands to a detached parent live as long as that parent', needsGc, async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  web.run(`
    globalThis.got = []
    globalThis.parent = document.createElement('div')
    ;(() => {
      const fragment = document.createDocumentFragment()
      const a = fragment.appendChild(document.createElement('a'))
      a.appendChild(document.createElement('em')).addEventListener('ping', () => got.push('em'))
      fragment.appendChild(document.createElement('b')).addEventListener('ping', () => got.push('b'))
      parent.appendChild(fragment)
      parent.append(document.createElement('hr'), 'text')
      parent.lastChild.previousSibling.tag = 'hr'
    })()
  `)
  web.endTask()
  await collect(web)
  web.run(`for (const n of parent.querySelectorAll('em, b')) n.dispatchEvent(new Event('ping'))`)
  assert.deepEqual(web.json('got'), ['em', 'b'])
  assert.equal(web.run('parent.querySelector("hr").tag'), 'hr')
})

test('a node moved from one held tree to another stays with the one it is in', needsGc, async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  web.run(`
    globalThis.one = document.createElement('div')
    globalThis.two = new WeakRef(document.createElement('div'))
    ;(() => {
      const moving = two.deref().appendChild(document.createElement('p'))
      moving.appendChild(document.createElement('span')).mark = 'moved'
      const stays = two.deref().appendChild(document.createElement('q'))
      globalThis.staysRef = new WeakRef(stays)
      one.appendChild(moving)
    })()
  `)
  web.endTask()
  await collect(web)
  web.endTask()
  await collect(web)
  assert.equal(web.run('two.deref()'), undefined, 'the tree left behind is collected')
  assert.equal(web.run('staysRef.deref()'), undefined)
  assert.equal(web.run('one.querySelector("span").mark'), 'moved')
})

test('the contents of a held template keep their wrappers', needsGc, async () => {
  using web = await page('<!doctype html><html><body><template id="t"><b>x</b></template></body></html>')
  web.run(`
    globalThis.detachedTemplate = document.createElement('template')
    detachedTemplate.innerHTML = '<i>y</i>'
    detachedTemplate.content.firstChild.mark = 'detached'
    document.getElementById('t').content.firstChild.mark = 'connected'
  `)
  web.endTask()
  await collect(web)
  assert.equal(web.run('detachedTemplate.content.firstChild.mark'), 'detached')
  assert.equal(web.run('document.getElementById("t").content.firstChild.mark'), 'connected')
})

test('a dropped subtree whose top was never wrapped stays whole while any part of it is held', needsGc, async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  web.run(`
    globalThis.heard = []
    const parent = document.createElement('div')
    parent.innerHTML = '<section><p><b>b</b></p><i>i</i></section>'
    parent.querySelector('b').addEventListener('ping', () => heard.push('b'))
    globalThis.i = parent.querySelector('i')
    parent.textContent = ''
  `)
  web.endTask()
  await collect(web)
  web.run('globalThis.section = i.parentNode; globalThis.i = null')
  web.endTask()
  await collect(web)
  web.run('section.querySelector("b").dispatchEvent(new Event("ping"))')
  assert.deepEqual(web.json('heard'), ['b'])
  assert.equal(web.run('section.parentNode'), null)
})

test('a live collection over a detached tree keeps the tree after GC', needsGc, async () => {
  using web = await page('<!doctype html><html><body></body></html>')
  web.run(`
    const tree = () => {
      const root = document.createElement('div')
      root.innerHTML = '<span class="c"><b class="c"></b><b class="c"></b><i></i></span><form><input name="a"><input name="b"></form>'
      return root
    }
    globalThis.lists = {
      byTag: tree().getElementsByTagName('b'),
      byClass: tree().getElementsByClassName('c'),
      children: tree().firstChild.children,
      childNodes: tree().firstChild.childNodes,
      elements: tree().querySelector('form').elements,
    }
  `)
  web.endTask()
  await collect(web)
  web.endTask()
  await collect(web)
  assert.deepEqual(web.json('Object.fromEntries(Object.entries(lists).map(([k, l]) => [k, l.length]))'), { byTag: 2, byClass: 3, children: 3, childNodes: 3, elements: 2 })
  web.run('lists.byTag[0].parentNode.append(document.createElement("b"))')
  assert.equal(web.run('lists.byTag.length'), 3, 'still live')
})

test('fresh nodes appended where they belong cost no subtree walks', async () => {
  using web = await page('<!doctype html><html><body><ul id="list"></ul></body></html>')
  const calls = callsOf(web, `
    const list = document.getElementById('list')
    const holder = globalThis.holder = document.createElement('div')
    for (let i = 0; i < 300; i++) {
      const li = document.createElement('li')
      li.textContent = 'item ' + i
      list.appendChild(li)
      const p = document.createElement('p')
      const b = p.appendChild(document.createElement('b'))
      b.textContent = 'b'
      holder.appendChild(p)
      p.innerHTML = '<i>x</i>'
      p.textContent = 'gone'
      p.appendChild(b)
    }
    document.body.appendChild(holder)
  `)
  assert.equal(calls.get('pinnedIn') ?? 0, 1, 'only attaching the built tree walks it')
  assert.equal(calls.get('treeRoots') ?? 0, 300, 'one regrouping per textContent that drops a wrapped child')
  assert.equal(web.internals.wrapperGroup(web.internals.idOf(web.run('holder.firstChild.firstChild'))), web.internals.wrapperGroup(web.internals.idOf(web.run('document.body'))))
})

test('every wrapper is grouped by its native tree through random mutations', async () => {
  using web = await page('<!doctype html><html><body><div id="host"></div></body></html>')
  let seed = 7
  const random = (n: number) => {
    seed = (seed * 1103515245 + 12345) & 0x7fffffff
    return seed % n
  }
  web.run(`
    globalThis.pool = [document.body, document.getElementById('host')]
    for (let i = 0; i < 24; i++) pool.push(document.createElement(i % 6 === 0 ? 'template' : 'div'))
    globalThis.pick = (i) => {
      const node = pool[i % pool.length]
      return node.localName === 'template' && i % 2 ? node.content : node
    }
    globalThis.step = (op, a, b) => {
      const x = pick(a), y = pick(b)
      try {
        switch (op) {
          case 0: x.appendChild(y); break
          case 1: if (y.parentNode) y.remove(); break
          case 2: x.replaceChildren(y); break
          case 3: x.textContent = ''; break
          case 4: if (x.nodeType === 1) x.innerHTML = '<p><i></i></p><b></b>'; break
          case 5: { const f = document.createDocumentFragment(); f.append(y, document.createElement('s')); x.appendChild(f); break }
          case 6: x.insertBefore(y, x.firstChild); break
          case 7: for (const n of x.querySelectorAll('*')) if (!pool.includes(n)) pool.push(n); break
          case 8: if (x.parentNode) x.parentNode.replaceChild(y, x); break
        }
      } catch (error) {
        if (!(error instanceof DOMException)) throw error
      }
    }
  `)
  for (let i = 0; i < 1500; i++) {
    web.run(`step(${random(9)}, ${random(1000)}, ${random(1000)})`)
    if (i % 25 !== 24) continue
    const count = web.run<number>('pool.length')
    const byRoot = new Map<number, Set<unknown>>()
    for (let k = 0; k < count; k++) {
      const id = web.internals.idOf(web.run(`pool[${k}]`))
      const root = web.dom.treeRoots(Uint32Array.of(id))[0]!
      const group = web.internals.wrapperGroup(id)
      if (group === null) assert.equal(root, id, `step ${i}: a wrapper outside any group heads its tree (node ${id})`)
      else assert.equal(group.root, root, `step ${i}: node ${id} is grouped by its tree root`)
      let seen = byRoot.get(root)
      if (!seen) byRoot.set(root, (seen = new Set()))
      seen.add(group ?? `alone ${id}`)
    }
    for (const [root, seen] of byRoot) assert.equal(seen.size, 1, `step ${i}: tree ${root} has one group, not ${seen.size}`)
  }
})

test('a pattern keeps a copy of its canvas: later drawing does not change it and the canvas may be collected', { skip: typeof globalThis.gc !== 'function' && 'needs --expose-gc' }, async () => {
  using web = await page('<!doctype html><html><body><canvas id="c" width="8" height="8"></canvas></body></html>')
  const main = web.internals.idOf(web.run('document.getElementById("c")'))
  const tile = web.internals.idOf(web.run(`globalThis.ctx = document.getElementById('c').getContext('2d')
    ;(() => {
      const tile = document.createElement('canvas')
      tile.width = tile.height = 2
      const t = tile.getContext('2d')
      t.fillStyle = '#f00'
      t.fillRect(0, 0, 1, 1)
      globalThis.pattern = ctx.createPattern(tile, 'repeat')
      t.fillStyle = '#000'
      t.fillRect(0, 0, 2, 2)
      return tile
    })()`))
  web.run('ctx.fillStyle = pattern; ctx.fillRect(0, 0, 8, 8)')
  web.endTask()
  await collect(web)
  const sent = (id: number) => (web.dom.canvasCommands.get(id) ?? []).flatMap((b: Uint8Array) => Array.from(b))
  const fill = sent(main)
  const at = fill.findIndex((v: number, i: number) => v === 4 && fill[i + 1] === 3 && fill[i + 2] === 1)
  assert.ok(at >= 0, 'a pattern fill style was sent')
  const source = new DataView(Uint8Array.from(fill.slice(at + 3, at + 7)).buffer).getUint32(0, true)
  assert.notEqual(source, tile, 'the pattern names a copy, not the canvas drawn on after createPattern')
  const copy = sent(source)
  const draw = copy.findIndex((v: number, i: number) => v === 45 && copy[i + 1] === 1)
  assert.ok(draw >= 0, 'the copy draws the canvas')
  assert.equal(new DataView(Uint8Array.from(copy.slice(draw + 2, draw + 6)).buffer).getUint32(0, true), tile)
  assert.equal(web.dom.freed.has(source), false, 'the copy lives as long as the pattern')
  web.run('pattern = null; ctx.fillStyle = "#fff"')
  web.endTask()
  await collect(web)
})
