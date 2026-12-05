import assert from 'node:assert/strict'
import { test } from 'node:test'
import { type Ast, parse, XPathError } from '../src/dom/xpath/syntax.ts'

const NS: Record<string, string> = { h: 'http://www.w3.org/1999/xhtml', s: 'http://www.w3.org/2000/svg', e: '' }
const resolve = (prefix: string) => NS[prefix] ?? null

function shape(ast: Ast): string {
  switch (ast.kind) {
    case 'number':
      return String(ast.value)
    case 'string':
      return JSON.stringify(ast.value)
    case 'variable':
      return `$${ast.name}`
    case 'negate':
      return `-(${shape(ast.operand)})`
    case 'binary':
      return `(${shape(ast.left)} ${ast.op} ${shape(ast.right)})`
    case 'call':
      return `${ast.name}(${ast.args.map(shape).join(', ')})`
    case 'filter':
      return `${shape(ast.primary)}${ast.predicates.map((p) => `[${shape(p)}]`).join('')}`
    case 'path': {
      const steps = ast.steps.map((step) => {
        const t = step.test
        const test = t.kind === 'name' ? `${t.namespace === null ? '' : `{${t.namespace}}`}${t.local}` : t.kind === 'pi' ? `pi(${t.target ?? ''})` : `${t.kind}()`
        return `${step.axis}::${test}${step.predicates.map((p) => `[${shape(p)}]`).join('')}`
      })
      return `${ast.absolute ? '/' : ''}${ast.start ? `${shape(ast.start)}/` : ''}${steps.join('/')}`
    }
  }
}

const read = (source: string) => shape(parse(source, resolve))

function fails(source: string, kind: 'SyntaxError' | 'NamespaceError'): void {
  assert.throws(() => parse(source, resolve), (error: unknown) => error instanceof XPathError && error.kind === kind, source)
}

test('XPath abbreviations expand to their full steps', () => {
  assert.equal(read('/'), '/')
  assert.equal(read('//p'), '/descendant-or-self::node()/child::p')
  assert.equal(read('.//*'), 'self::node()/descendant-or-self::node()/child::*')
  assert.equal(read('../@id'), 'parent::node()/attribute::id')
  assert.equal(read('a//b'), 'child::a/descendant-or-self::node()/child::b')
  assert.equal(read('@*'), 'attribute::*')
  assert.equal(read('ancestor-or-self :: node()'), 'ancestor-or-self::node()')
  assert.equal(read('processing-instruction("x")'), 'child::pi(x)')
  assert.equal(read('processing-instruction()'), 'child::pi()')
  assert.equal(read('text()|comment()'), '(child::text() | child::comment())')
})

test('XPath operators bind as the grammar says', () => {
  assert.equal(read('1 + 2 * 3'), '(1 + (2 * 3))')
  assert.equal(read('1 - 2 - 3'), '((1 - 2) - 3)')
  assert.equal(read('a or b and c'), '(child::a or (child::b and child::c))')
  assert.equal(read('1 = 2 != 3'), '((1 = 2) != 3)')
  assert.equal(read('1 < 2 >= 3'), '((1 < 2) >= 3)')
  assert.equal(read('--1'), '-(-(1))')
  assert.equal(read('5 - - 2'), '(5 - -(2))')
  assert.equal(read('- a | b'), '-((child::a | child::b))')
  assert.equal(read('6 div 2 mod 4'), '((6 div 2) mod 4)')
})

test('a * or an NCName after an operand is an operator, elsewhere a name', () => {
  assert.equal(read('* * *'), '(child::* * child::*)')
  assert.equal(read('div div div'), '(child::div div child::div)')
  assert.equal(read('mod mod mod'), '(child::mod mod child::mod)')
  assert.equal(read('and and and'), '(child::and and child::and)')
  assert.equal(read('or|and'), '(child::or | child::and)')
  assert.equal(read('@*[1]*2'), '(attribute::*[1] * 2)')
  assert.equal(read('count(*)'), 'count(child::*)')
  assert.equal(read('node'), 'child::node')
  assert.equal(read('text'), 'child::text')
  fails('a b', 'SyntaxError')
  fails('1 foo 2', 'SyntaxError')
})

test('numbers and literals follow XPath 1.0 lexical rules', () => {
  assert.equal(read('.5'), '0.5')
  assert.equal(read('5.'), '5')
  assert.equal(read('007.50'), '7.5')
  assert.equal(read(`'a"b'`), '"a\\"b"')
  assert.equal(read(`"a'b"`), '"a\'b"')
  assert.equal(read(' \t\r\n.\r\n\t '), 'self::node()')
  fails('1e3', 'SyntaxError')
  fails('’xyz’', 'SyntaxError')
  fails('\x0B\x0C .', 'SyntaxError')
  fails('　 .', 'SyntaxError')
  fails('"open', 'SyntaxError')
})

test('filter expressions, paths from them and variables', () => {
  assert.equal(read('(//a)[2]'), '/descendant-or-self::node()/child::a[2]')
  assert.equal(read('(a|b)[last()]/c'), '(child::a | child::b)[last()]/child::c')
  assert.equal(read('id("x")//b'), 'id("x")/descendant-or-self::node()/child::b')
  assert.equal(read('$x'), '$x')
  assert.equal(read('$h:x'), '$h:x')
  fails('$p:x', 'SyntaxError')
  assert.equal(read('a[$x]'), 'child::a[$x]')
})

test('functions are checked by name and arity at parse time', () => {
  assert.equal(read('concat(1, 2, 3, 4)'), 'concat(1, 2, 3, 4)')
  assert.equal(read('substring("abc", 2)'), 'substring("abc", 2)')
  fails('foo()', 'SyntaxError')
  fails('true(1)', 'SyntaxError')
  fails('concat("a")', 'SyntaxError')
  fails('substring("a", 1, 2, 3)', 'SyntaxError')
  fails('count()', 'SyntaxError')
  fails('h:count(a)', 'SyntaxError')
})

test('prefixes resolve at parse time; an unresolvable one is a NamespaceError', () => {
  assert.equal(read('//h:div'), '/descendant-or-self::node()/child::{http://www.w3.org/1999/xhtml}div')
  assert.equal(read('s:*'), 'child::{http://www.w3.org/2000/svg}*')
  assert.equal(read('@e:x'), 'attribute::{}x')
  fails('//x:a', 'NamespaceError')
  fails('x:*', 'NamespaceError')
  assert.throws(() => parse('//h:div', null), (error: unknown) => error instanceof XPathError && error.kind === 'NamespaceError')
})

test('malformed expressions are SyntaxErrors', () => {
  for (const source of ['', '//[', '/[1]', 'a/', 'a//', '(1', '1)', 'a[', 'a[]', '@', 'child::', 'foo::a', '.[1]', '..[1]', 'a::b', '!a', '1 !', '$', '$1', 'a:', ':a', '| a', 'a |']) {
    fails(source, 'SyntaxError')
  }
})
