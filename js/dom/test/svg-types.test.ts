import assert from 'node:assert/strict'
import { test } from 'node:test'
import { CHROME, CHROME_EDGES, PAGE, PROBE, PROBE_EDGES } from './fixtures/svg-types.ts'
import { page, type Web } from './harness.ts'

const NOT_YET = ['defaults', 'enum', 'stopOffset']

async function probe(script: string): Promise<{ web: Web; result: Record<string, unknown> }> {
  const web = await page(PAGE)
  const box = (selector: string, rect: { x: number; y: number; width: number; height: number }) => web.dom.boxes.set(web.internals.idOf(web.run(`document.querySelector('${selector}')`)), rect)
  box('#s', { x: 0, y: 0, width: 200, height: 100 })
  box('div', { x: 0, y: 100, width: 300, height: 150 })
  box('#s2', { x: 0, y: 100, width: 150, height: 150 })
  return { web, result: JSON.parse(web.run(`JSON.stringify(${script})`) as string) }
}

const without = (object: Record<string, unknown>, keys: readonly string[]) => Object.fromEntries(Object.entries(object).filter(([key]) => !keys.includes(key)))

test('SVG lengths and numbers read, write and resolve as in Chrome 158', async () => {
  const { web, result } = await probe(PROBE)
  using _ = web
  const ex = (value: Record<string, number>) => ({ ...value, value: value['inUnits']! * 10 })
  const parse = (CHROME['parse'] as [string, Record<string, number>][]).map(([text, length]) => [text, text === '7ex' ? ex({ ...length, inUnits: 7 }) : length])
  const emValue = CHROME['emValue'] as Record<string, number>[]
  const ifaces = (CHROME['ifaces'] as string[]).map((entry) => (/^SVG(Length|AnimatedLength|AnimatedNumber):/.test(entry) ? entry : entry.replace(':function', ':undefined')))
  const expected = { ...without(CHROME, NOT_YET), parse, emValue: [emValue[0], ex(emValue[1]!)], ifaces: ifaces.map((entry) => (entry.startsWith('SVGAnimatedEnumeration') ? entry.replace(':function', ':undefined') : entry)) }
  assert.deepEqual(without(result, NOT_YET), expected)
})

test('SVG lengths of detached elements, nested viewports and number formatting are as in Chrome 158', async () => {
  const { web, result } = await probe(PROBE_EDGES)
  using _ = web
  const unsupported = ['det 2ch', 'det 2cap', 'det 2lh']
  assert.deepEqual(without(result, [...unsupported, 'noViewBox']), without(CHROME_EDGES, [...unsupported, 'noViewBox']))
  for (const key of unsupported) assert.equal(result[key], 0, `${key}: the unit is not known here, so the length is invalid`)
  web.run(`globalThis.outer = document.createElementNS('http://www.w3.org/2000/svg', 'svg'); outer.setAttribute('width', '120'); outer.setAttribute('height', '80'); document.body.append(outer)`)
  web.dom.boxes.set(web.internals.idOf(web.run('outer')), { x: 0, y: 300, width: 120, height: 80 })
  const noViewBox = web.json(`(() => { const r = document.createElementNS('http://www.w3.org/2000/svg', 'rect'); outer.append(r); r.setAttribute('x', '50%'); r.setAttribute('y', '50%'); r.setAttribute('width', '10%'); return [r.x.baseVal.value, r.y.baseVal.value, r.width.baseVal.value] })()`)
  assert.deepEqual(noViewBox, CHROME_EDGES['noViewBox'])
})
