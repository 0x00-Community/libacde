import { NONE, NodeType } from '../native'
import { dom } from './realm'

export function disabledNode(id: number): boolean {
  if (dom.hasAttribute(id, 'disabled')) return true
  for (let child = id, at = dom.parent(id); at !== NONE && dom.nodeType(at) === NodeType.Element; child = at, at = dom.parent(at)) {
    if (dom.localName(at) !== 'fieldset' || !dom.hasAttribute(at, 'disabled')) continue
    const legend = dom.children(at).find((node) => dom.localName(node) === 'legend')
    if (child !== legend) return true
  }
  return false
}
