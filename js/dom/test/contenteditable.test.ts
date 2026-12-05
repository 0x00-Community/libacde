import assert from 'node:assert/strict'
import { test } from 'node:test'
import { page, type Web } from './harness.ts'

interface Typed {
  readonly log: readonly (readonly unknown[])[]
  readonly html: string
  readonly sel: string
}

async function editor(html: string, place = ''): Promise<Web & { caret: string }> {
  const web = await page(`<!doctype html><html><body>${html}</body></html>`)
  web.internals.input.onKeyDefault = (target, key, _code, modifiers) =>
    void web.internals.editing.editKey(target as never, key, !!(modifiers.ctrl || modifiers.meta), !!modifiers.shift)
  const caret = web.run<string>(`
    globalThis.desc = (n) => n ? (n.nodeType === 3 ? '#text"' + n.data + '"' : n.nodeName.toLowerCase() + (n.id ? '#' + n.id : '')) : 'null'
    globalThis.rng = (r) => desc(r.startContainer) + ':' + r.startOffset + '-' + desc(r.endContainer) + ':' + r.endOffset
    globalThis.log = []
    globalThis.ed = document.getElementById('ed')
    for (const t of ['beforeinput', 'input']) ed.addEventListener(t, (e) => log.push([t, e.inputType, e.data, e.cancelable, e.getTargetRanges().map(rng).join('|'), t === 'input' ? ed.innerHTML : '']))
    ed.focus()
    ;${place}
    'caret ' + desc(getSelection().anchorNode) + ':' + getSelection().anchorOffset
  `)
  return Object.assign(web, { caret })
}

function press(web: Web, key: string, shift = false): void {
  const code = key.length === 1 ? `Key${key.toUpperCase()}` : key
  web.internals.input.key('keydown', key, code, shift ? { modifiers: { shift: true } } : {})
  web.internals.input.key('keyup', key, code)
}

function typed(web: Web): Typed {
  return web.json<Typed>(`(() => {
    const s = getSelection()
    const out = { log, html: ed.innerHTML, sel: desc(s.anchorNode) + ':' + s.anchorOffset + (s.isCollapsed ? '' : ' to ' + desc(s.focusNode) + ':' + s.focusOffset) }
    globalThis.log = []
    return out
  })()`)
}

test('contenteditable: focus() puts the caret in the first text, and typing goes there with its target range', async () => {
  using web = await editor('<div id="ed" contenteditable><p>hello</p></div>')
  assert.equal(web.caret, 'caret #text"hello":0')
  press(web, 'x')
  assert.deepEqual(typed(web), {
    log: [['beforeinput', 'insertText', 'x', true, '#text"hello":0-#text"hello":0', ''], ['input', 'insertText', 'x', false, '', '<p>xhello</p>']],
    html: '<p>xhello</p>',
    sel: '#text"xhello":1',
  })
})

test('contenteditable: Enter splits the paragraph, as insertParagraph; typing replaces the new line\'s <br>', async () => {
  using web = await editor('<div id="ed" contenteditable><p>hello</p></div>', 'getSelection().collapse(ed.firstChild.firstChild, 5)')
  press(web, 'Enter')
  assert.deepEqual(typed(web), {
    log: [['beforeinput', 'insertParagraph', null, true, '#text"hello":5-#text"hello":5', ''], ['input', 'insertParagraph', null, false, '', '<p>hello</p><p><br></p>']],
    html: '<p>hello</p><p><br></p>',
    sel: 'p:0',
  })
  web.run(`document.execCommand('insertText', false, 'w')`)
  assert.deepEqual(typed(web), { log: [['input', 'insertText', 'w', false, '', '<p>hello</p><p>w</p>']], html: '<p>hello</p><p>w</p>', sel: '#text"w":1' })
})

test('contenteditable: where Enter splits, as in Chrome', async () => {
  const cases: [string, string, string, string, string][] = [
    ['<div id="ed" contenteditable>abcdef</div>', 'getSelection().collapse(ed.firstChild, 3)', '#text"abcdef":3', 'abc<div>def</div>', '#text"def":0'],
    ['<div id="ed" contenteditable>abc</div>', 'getSelection().collapse(ed.firstChild, 3)', '#text"abc":3', 'abc<div><br></div>', 'div:0'],
    ['<div id="ed" contenteditable>abc</div>', 'getSelection().collapse(ed.firstChild, 0)', '#text"abc":0', '<div><br></div>abc', '#text"abc":0'],
    ['<div id="ed" contenteditable><p>hello</p></div>', 'getSelection().collapse(ed.firstChild.firstChild, 2)', '#text"hello":2', '<p>he</p><p>llo</p>', '#text"llo":0'],
    ['<div id="ed" contenteditable><p>hello</p></div>', 'getSelection().collapse(ed.firstChild.firstChild, 0)', '#text"hello":0', '<p><br></p><p>hello</p>', '#text"hello":0'],
    ['<div id="ed" contenteditable><p>he<b>llo</b></p></div>', `getSelection().collapse(ed.querySelector('b').firstChild, 1)`, '#text"llo":1', '<p>he<b>l</b></p><p><b>lo</b></p>', '#text"lo":0'],
    ['<div id="ed" contenteditable><p class="a" id="x" style="color:red">hello</p></div>', 'getSelection().collapse(ed.firstChild.firstChild, 2)', '#text"hello":2',
      '<p class="a" id="x" style="color:red">he</p><p class="a" id="x" style="color:red">llo</p>', '#text"llo":0'],
    ['<div id="ed" contenteditable><h1>hello</h1></div>', 'getSelection().collapse(ed.firstChild.firstChild, 5)', '#text"hello":5', '<h1>hello</h1><div><br></div>', 'div:0'],
    ['<div id="ed" contenteditable><ul><li>one</li></ul></div>', `getSelection().collapse(ed.querySelector('li').firstChild, 3)`, '#text"one":3', '<ul><li>one</li><li><br></li></ul>', 'li:0'],
  ]
  for (const [html, place, range, after, sel] of cases) {
    using web = await editor(html, place)
    press(web, 'Enter')
    assert.deepEqual(typed(web), {
      log: [['beforeinput', 'insertParagraph', null, true, `${range}-${range}`, ''], ['input', 'insertParagraph', null, false, '', after]],
      html: after,
      sel,
    }, html)
  }
})

test('contenteditable: Shift+Enter inserts a <br>, with a second one to hold an empty last line until typing replaces it', async () => {
  {
    using web = await editor('<div id="ed" contenteditable><p>hello</p></div>', 'getSelection().collapse(ed.firstChild.firstChild, 2)')
    press(web, 'Enter', true)
    assert.deepEqual(typed(web), {
      log: [['beforeinput', 'insertLineBreak', null, true, '#text"hello":2-#text"hello":2', ''], ['input', 'insertLineBreak', null, false, '', '<p>he<br>llo</p>']],
      html: '<p>he<br>llo</p>',
      sel: '#text"llo":0',
    })
  }
  using web = await editor('<div id="ed" contenteditable><p>hello</p></div>', 'getSelection().collapse(ed.firstChild.firstChild, 5)')
  press(web, 'Enter', true)
  assert.deepEqual(typed(web), {
    log: [['beforeinput', 'insertLineBreak', null, true, '#text"hello":5-#text"hello":5', ''], ['input', 'insertLineBreak', null, false, '', '<p>hello<br><br></p>']],
    html: '<p>hello<br><br></p>',
    sel: 'p:2',
  })
  press(web, 'x')
  assert.deepEqual(typed(web), {
    log: [['beforeinput', 'insertText', 'x', true, 'p:2-p:2', ''], ['input', 'insertText', 'x', false, '', '<p>hello<br>x</p>']],
    html: '<p>hello<br>x</p>',
    sel: '#text"x":1',
  })
})

test('contenteditable=plaintext-only: Enter is insertLineBreak, a "\n" text node of its own, with no target ranges, as in Chrome', async () => {
  const kids = (web: Web) => web.json<string[]>(`[...ed.childNodes].map(desc)`)
  {
    using web = await editor('<div id="ed" contenteditable="plaintext-only">abc</div>', 'getSelection().collapse(ed.firstChild, 1)')
    press(web, 'Enter')
    assert.deepEqual(typed(web), {
      log: [['beforeinput', 'insertLineBreak', null, true, '', ''], ['input', 'insertLineBreak', null, false, '', 'a\nbc']],
      html: 'a\nbc',
      sel: '#text"bc":0',
    })
    assert.deepEqual(kids(web), ['#text"a"', '#text"\n"', '#text"bc"'])
  }
  {
    using web = await editor('<div id="ed" contenteditable="plaintext-only">abc</div>', 'getSelection().collapse(ed.firstChild, 3)')
    press(web, 'Enter')
    assert.deepEqual(typed(web), {
      log: [['beforeinput', 'insertLineBreak', null, true, '', ''], ['input', 'insertLineBreak', null, false, '', 'abc\n\n']],
      html: 'abc\n\n',
      sel: '#text"\n":0',
    }, 'a newline at the end gets a second one, so the empty last line shows')
    assert.deepEqual(kids(web), ['#text"abc"', '#text"\n"', '#text"\n"'])
    press(web, 'x')
    assert.deepEqual(typed(web), {
      log: [['beforeinput', 'insertText', 'x', true, '', ''], ['input', 'insertText', 'x', false, '', 'abc\nx']],
      html: 'abc\nx',
      sel: '#text"x":1',
    }, 'typing replaces the second newline')
    assert.deepEqual(kids(web), ['#text"abc"', '#text"\n"', '#text"x"'])
  }
  using web = await editor('<div id="ed" contenteditable="plaintext-only">abc</div>', 'getSelection().collapse(ed.firstChild, 3)')
  press(web, 'Enter')
  typed(web)
  press(web, 'Backspace')
  assert.deepEqual(typed(web), {
    log: [['beforeinput', 'deleteContentBackward', null, true, '', ''], ['input', 'deleteContentBackward', null, false, '', 'abc\n']],
    html: 'abc\n',
    sel: '#text"abc":3',
  }, 'Backspace on the empty last line takes it away')
})

test('contenteditable: Backspace and Delete delete across nodes, join blocks, and fire beforeinput with what they would delete', async () => {
  const cases: [string, string, string, string, string, string][] = [
    ['<div id="ed" contenteditable><p>ab<b>cd</b></p></div>', `getSelection().collapse(ed.querySelector('b').firstChild, 0)`, 'Backspace', '#text"ab":1-#text"ab":2', '<p>a<b>cd</b></p>', '#text"a":1'],
    ['<div id="ed" contenteditable><p>ab<b>cd</b></p></div>', 'getSelection().collapse(ed.firstChild, 1)', 'Backspace', '#text"ab":1-#text"ab":2', '<p>a<b>cd</b></p>', '#text"a":1'],
    ['<div id="ed" contenteditable><p>ab</p><p>cd</p></div>', 'getSelection().collapse(ed.lastChild.firstChild, 0)', 'Backspace', '#text"ab":2-p:0', '<p>abcd</p>', '#text"abcd":2'],
    ['<div id="ed" contenteditable><p>ab</p><p>cd</p></div>', 'getSelection().collapse(ed.firstChild.firstChild, 2)', 'Delete', '#text"ab":2-p:0', '<p>abcd</p>', '#text"abcd":2'],
    ['<div id="ed" contenteditable>ab<div>cd</div></div>', 'getSelection().collapse(ed.lastChild.firstChild, 0)', 'Backspace', '#text"ab":2-div:0', 'abcd', '#text"abcd":2'],
    ['<div id="ed" contenteditable><p>a</p></div>', 'getSelection().collapse(ed.firstChild.firstChild, 1)', 'Backspace', '#text"a":0-#text"a":1', '<p><br></p>', 'p:0'],
    ['<div id="ed" contenteditable><p>ab</p><p><br></p></div>', 'getSelection().collapse(ed.lastChild, 0)', 'Backspace', '#text"ab":2-p:0', '<p>ab</p>', '#text"ab":2'],
    ['<div id="ed" contenteditable><p>a👍🏽b</p></div>', 'getSelection().collapse(ed.firstChild.firstChild, 5)', 'Backspace', '#text"a👍🏽b":1-#text"a👍🏽b":5', '<p>ab</p>', '#text"ab":1'],
  ]
  for (const [html, place, key, range, after, sel] of cases) {
    using web = await editor(html, place)
    press(web, key)
    const inputType = key === 'Delete' ? 'deleteContentForward' : 'deleteContentBackward'
    assert.deepEqual(typed(web), { log: [['beforeinput', inputType, null, true, range, ''], ['input', inputType, null, false, '', after]], html: after, sel }, `${html} ${key}`)
  }
})

test('contenteditable: Backspace at the start of the host fires beforeinput and changes nothing', async () => {
  using web = await editor('<div id="ed" contenteditable><p>ab</p></div>', 'getSelection().collapse(ed.firstChild.firstChild, 0)')
  press(web, 'Backspace')
  assert.deepEqual(typed(web), { log: [['beforeinput', 'deleteContentBackward', null, true, '#text"ab":0-#text"ab":0', '']], html: '<p>ab</p>', sel: '#text"ab":0' })
})

test('contenteditable: an empty host takes text, keeps a <br> when emptied, and Enter in it adds a <div>', async () => {
  using web = await editor('<div id="ed" contenteditable></div>')
  assert.equal(web.caret, 'caret div#ed:0')
  press(web, 'x')
  assert.deepEqual(typed(web), {
    log: [['beforeinput', 'insertText', 'x', true, 'div#ed:0-div#ed:0', ''], ['input', 'insertText', 'x', false, '', 'x']],
    html: 'x',
    sel: '#text"x":1',
  })
  press(web, 'Backspace')
  assert.deepEqual(typed(web), {
    log: [['beforeinput', 'deleteContentBackward', null, true, '#text"x":0-#text"x":1', ''], ['input', 'deleteContentBackward', null, false, '', '<br>']],
    html: '<br>',
    sel: 'div#ed:0',
  })
  press(web, 'Enter')
  assert.deepEqual(typed(web), {
    log: [['beforeinput', 'insertParagraph', null, true, 'div#ed:0-div#ed:0', ''], ['input', 'insertParagraph', null, false, '', '<br><div><br></div>']],
    html: '<br><div><br></div>',
    sel: 'div:0',
  })
})

test('contenteditable: typing in an empty <p> replaces its <br>', async () => {
  using web = await editor('<div id="ed" contenteditable><p><br></p></div>')
  assert.equal(web.caret, 'caret p:0')
  press(web, 'x')
  assert.deepEqual(typed(web), {
    log: [['beforeinput', 'insertText', 'x', true, 'p:0-p:0', ''], ['input', 'insertText', 'x', false, '', '<p>x</p>']],
    html: '<p>x</p>',
    sel: '#text"x":1',
  })
})

test('contenteditable: typing or Backspace over a selection deletes it first, joining the blocks it spans', async () => {
  const span = 'getSelection().setBaseAndExtent(ed.firstChild.firstChild, 2, ed.lastChild.firstChild, 2)'
  {
    using web = await editor('<div id="ed" contenteditable><p>hello</p><p>world</p></div>', span)
    press(web, 'x')
    assert.deepEqual(typed(web), {
      log: [['beforeinput', 'insertText', 'x', true, '#text"hello":2-#text"world":2', ''], ['input', 'insertText', 'x', false, '', '<p>hexrld</p>']],
      html: '<p>hexrld</p>',
      sel: '#text"hexrld":3',
    })
  }
  {
    using web = await editor('<div id="ed" contenteditable><p>hello</p><p>world</p></div>', span)
    press(web, 'Backspace')
    assert.deepEqual(typed(web), {
      log: [['beforeinput', 'deleteContentBackward', null, true, '#text"hello":2-#text"world":2', ''], ['input', 'deleteContentBackward', null, false, '', '<p>herld</p>']],
      html: '<p>herld</p>',
      sel: '#text"herld":2',
    })
  }
  using web = await editor('<div id="ed" contenteditable><p>he<b>ll</b>o</p></div>', `getSelection().setBaseAndExtent(ed.firstChild.firstChild, 1, ed.querySelector('b').firstChild, 1)`)
  press(web, 'x')
  assert.deepEqual(typed(web), {
    log: [['beforeinput', 'insertText', 'x', true, '#text"he":1-#text"ll":1', ''], ['input', 'insertText', 'x', false, '', '<p>hx<b>l</b>o</p>']],
    html: '<p>hx<b>l</b>o</p>',
    sel: '#text"hx":2',
  })
})

test('contenteditable: an editor that cancels beforeinput gets every key as an intent and nothing changes behind it', async () => {
  using web = await editor('<div id="ed" contenteditable><p>ab</p><p>cd</p></div>', `getSelection().collapse(ed.lastChild.firstChild, 0)
    ed.addEventListener('beforeinput', (e) => e.preventDefault())`)
  for (const [key, shift] of [['x', false], ['Enter', false], ['Enter', true], ['Backspace', false], ['Delete', false]] as const) press(web, key, shift)
  assert.deepEqual(typed(web), {
    log: [
      ['beforeinput', 'insertText', 'x', true, '#text"cd":0-#text"cd":0', ''],
      ['beforeinput', 'insertParagraph', null, true, '#text"cd":0-#text"cd":0', ''],
      ['beforeinput', 'insertLineBreak', null, true, '#text"cd":0-#text"cd":0', ''],
      ['beforeinput', 'deleteContentBackward', null, true, '#text"ab":2-p:0', ''],
      ['beforeinput', 'deleteContentForward', null, true, '#text"cd":0-#text"cd":1', ''],
    ],
    html: '<p>ab</p><p>cd</p>',
    sel: '#text"cd":0',
  })
})

test('contenteditable: a selection outside the focused host is not edited', async () => {
  using web = await editor('<div id="ed" contenteditable>ab</div><p id="out">out</p>', `getSelection().collapse(document.getElementById('out').firstChild, 1)`)
  press(web, 'x')
  assert.deepEqual(typed(web), { log: [], html: 'ab', sel: '#text"out":1' })
  assert.equal(web.run(`document.getElementById('out').textContent`), 'out')
})
