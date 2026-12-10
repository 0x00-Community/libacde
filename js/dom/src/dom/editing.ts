import { fire } from '../core/event'
import { NONE } from '../native'
import { LOCAL, noteMarkup, type Element } from './element'
import { InputEvent } from './events'
import { deleteSpan, deletion, deletionLength, editingHostOf, holds, insertAt, insertLineBreak as breakLine, insertNewline, insertParagraph as splitParagraph, plaintextOnly, type Point, type Span } from './editinghost'
import { EDITING_HOST } from './focus'
import { disabledControl, fieldSelection, replaceFieldText, setFieldSelection, submitImplicitly, type TextField } from './forms'
import * as history from './history'
import type { HTMLElement } from './html'
import { getSelection, Range, StaticRange } from './range'
import { dom, ID, wrap, inner } from './realm'

export { disabledControl } from './forms'

const TEXT_TYPES = new Set(['text', 'search', 'url', 'email', 'password', 'tel', 'number'])
const READ_ONLY_TYPES = new Set(['text', 'search', 'url', 'tel', 'email', 'password', 'date', 'month', 'week', 'time', 'datetime-local', 'number'])

export function textField(target: Element): TextField | null {
  if (target[LOCAL] === 'textarea') return target as unknown as TextField
  if (target[LOCAL] !== 'input') return null
  return TEXT_TYPES.has((target as unknown as { type: string }).type) ? (target as unknown as TextField) : null
}

export function readOnlyControl(element: Element): boolean {
  if (!dom.hasAttribute(element[ID], 'readonly')) return false
  if (element[LOCAL] === 'textarea') return true
  return element[LOCAL] === 'input' && READ_ONLY_TYPES.has((element as unknown as { type: string }).type)
}

function mutableControl(element: Element): boolean {
  return !disabledControl(element) && !readOnlyControl(element)
}

export function editable(target: Element): boolean {
  return !!inner((target as HTMLElement), 'isContentEditable') || dom.closest(target[ID], EDITING_HOST) !== NONE
}

export function selectedText(target: Element): string {
  const field = textField(target)
  if (!field) return getSelection().toString()
  const { start, end } = fieldSelection(field)
  return field.value.slice(start, end)
}

function dataOf(inputType: string, text: string): string | null {
  return inputType === 'insertLineBreak' || inputType === 'insertParagraph' || !text ? null : text
}

function beforeInput(target: Element, inputType: string, data: string | null, spans: readonly Span[] = []): boolean {
  const composing = inputType === 'insertCompositionText'
  const targetRanges = spans.map(({ start, end }) => new StaticRange({ startContainer: start.node, startOffset: start.offset, endContainer: end.node, endOffset: end.offset }))
  return fire(target, new InputEvent('beforeinput', { bubbles: true, cancelable: !composing, composed: true, inputType, data, isComposing: composing, targetRanges })) || composing
}

function afterInput(target: Element, inputType: string, data: string | null): void {
  fire(target, new InputEvent('input', { bubbles: true, composed: true, inputType, data, isComposing: inputType === 'insertCompositionText' }))
}

function replaceField(field: TextField, text: string, from: number, to: number, inputType: string, before: boolean): void {
  const data = dataOf(inputType, text)
  if (before && !beforeInput(field, inputType, data)) return
  history.edit(field, inputType, () => replaceFieldText(field, from, to, text))
  afterInput(field, inputType, data)
}

interface Editing {
  readonly host: Element
  readonly start: Point
  readonly end: Point
  readonly collapsed: boolean
}

function editingAt(target: Element): Editing | null {
  if (!editable(target)) return null
  const host = wrap<Element>(editingHostOf(target[ID]))
  const selection = getSelection()
  if (!host || selection.rangeCount === 0) return null
  const range = selection.getRangeAt(0)
  const start = { node: range.startContainer, offset: range.startOffset }
  const end = { node: range.endContainer, offset: range.endOffset }
  if (!holds(host, start.node) || !holds(host, end.node)) return null
  return { host, start, end, collapsed: range.collapsed }
}

function editHost(target: Element, inputType: string, data: string | null, before: boolean, span: (at: Editing) => Span | null, change: (at: Editing) => Point | null): boolean {
  const at = editingAt(target)
  if (!at) return false
  const range = span(at)
  if (before && !beforeInput(at.host, inputType, data, range && !plaintextOnly(at.host) ? [range] : [])) return true
  const now = editingAt(target)
  const caret = now && change(now)
  if (!now || !caret) return true
  getSelection().collapse(caret.node, caret.offset)
  afterInput(now.host, inputType, data)
  return true
}

function selected(at: Editing): Span {
  return { start: at.start, end: at.end }
}

function cleared(at: Editing): Point {
  return at.collapsed ? at.start : deleteSpan(at.host, at.start, at.end)
}

export function insertText(target: Element, text: string, inputType = 'insertText', before = true): boolean {
  const field = textField(target)
  if (field) {
    if (!mutableControl(field)) {
      if (before && inputType === 'insertText' && !disabledControl(field)) beforeInput(field, inputType, dataOf(inputType, text))
      return false
    }
    if (field[LOCAL] === 'input' && (inputType === 'insertLineBreak' || inputType === 'insertParagraph')) return false
    const { start, end } = fieldSelection(field)
    replaceField(field, text, start, end, inputType, before)
    return true
  }
  return editHost(target, inputType, dataOf(inputType, text), before, selected, (at) => {
    if (!text && at.collapsed) return null
    const point = cleared(at)
    return text ? insertAt(at.host, point, text) : point
  })
}

export function insertParagraph(target: Element, before = true): boolean {
  if (textField(target)) return insertText(target, '\n', 'insertParagraph', before)
  return editHost(target, 'insertParagraph', null, before, selected, (at) => {
    const point = cleared(at)
    return plaintextOnly(at.host) ? insertNewline(at.host, point) : splitParagraph(at.host, point)
  })
}

export function insertLineBreak(target: Element, before = true): boolean {
  if (textField(target)) return insertText(target, '\n', 'insertLineBreak', before)
  return editHost(target, 'insertLineBreak', null, before, selected, (at) => {
    const point = cleared(at)
    return plaintextOnly(at.host) ? insertNewline(at.host, point) : breakLine(at.host, point)
  })
}

function enter(target: Element, shift: boolean): boolean {
  const host = wrap<Element>(editingHostOf(target[ID]))
  return shift || (host !== null && plaintextOnly(host)) ? insertLineBreak(target) : insertParagraph(target)
}

export function insertHTML(target: Element, html: string, before = true): boolean {
  if (textField(target)) return insertText(target, html, 'insertText', before)
  return editHost(target, 'insertHTML', html, before, selected, (at) => {
    const point = cleared(at)
    const range = new Range()
    range.setStart(point.node, point.offset)
    noteMarkup(html)
    const fragment = range.createContextualFragment(html)
    const last = fragment.lastChild
    range.insertNode(fragment)
    const parent = last && inner(last, 'parentNode')
    return last && parent ? { node: parent, offset: dom.childNodes(parent[ID]).indexOf(last[ID]) + 1 } : point
  })
}

export function deleteText(target: Element, forward: boolean, before = true): boolean {
  const inputType = forward ? 'deleteContentForward' : 'deleteContentBackward'
  const field = textField(target)
  if (field) {
    if (!mutableControl(field)) return false
    const { start, end } = fieldSelection(field)
    const value = field.value
    if (start !== end) replaceField(field, '', start, end, inputType, before)
    else {
      const units = deletionLength(value, start, forward)
      if (units) replaceField(field, '', forward ? start : start - units, forward ? start + units : start, inputType, before)
    }
    return true
  }
  return editHost(target, inputType, null, before, (at) => (at.collapsed ? deletion(at.host, at.start, forward).span : selected(at)), (at) => {
    if (!at.collapsed) return deleteSpan(at.host, at.start, at.end)
    const step = deletion(at.host, at.start, forward)
    return step.apply ? step.apply() : null
  })
}

export function deleteSurrounding(target: Element, offset: number, length: number): void {
  const field = textField(target)
  if (!field || !mutableControl(field)) return
  const cursor = fieldSelection(field).end
  const from = Math.max(0, cursor + offset)
  replaceField(field, '', from, Math.min(field.value.length, from + length), 'deleteContent', true)
}

export function selectAll(target: Element): boolean {
  const field = textField(target)
  if (field) {
    ;(field as unknown as { select(): void }).select()
    return true
  }
  if (!editable(target)) return false
  getSelection().selectAllChildren(wrap<Element>(editingHostOf(target[ID])) ?? target)
  return true
}

export function undo(target: Element, before = true): boolean {
  const field = textField(target)
  return !!field && mutableControl(field) && history.undo(field, before)
}

export function redo(target: Element, before = true): boolean {
  const field = textField(target)
  return !!field && mutableControl(field) && history.redo(field, before)
}

export function canUndo(target: Element): boolean {
  const field = textField(target)
  return !!field && mutableControl(field) && history.canUndo(field)
}

export function canRedo(target: Element): boolean {
  const field = textField(target)
  return !!field && mutableControl(field) && history.canRedo(field)
}

export function editKey(target: Element, key: string, ctrl: boolean, shift = false): boolean {
  const field = textField(target)
  if (!field && !editable(target)) return false
  const lower = key.toLowerCase()
  if (key.length === 1 && !ctrl) insertText(target, key)
  else if (key === 'Backspace' || key === 'Delete') deleteText(target, key === 'Delete')
  else if (key === 'a' && ctrl) selectAll(target)
  else if (key === 'Enter' && !field) return !ctrl && enter(target, shift)
  else if (!field) return false
  else if (ctrl && lower === 'z') void (shift ? redo(target) : undo(target))
  else if (ctrl && lower === 'y' && !shift) redo(target)
  else if (key === 'Enter' && field[LOCAL] === 'textarea') insertText(target, '\n', 'insertLineBreak')
  else if (key === 'Enter') enterField(field)
  else return moveCaret(field, key)
  return true
}

function enterField(field: TextField): void {
  if (disabledControl(field)) return
  if (readOnlyControl(field) || beforeInput(field, 'insertLineBreak', null)) submitImplicitly(field)
}

function moveCaret(field: TextField, key: string): boolean {
  const { start, end } = fieldSelection(field)
  const length = field.value.length
  const at = key === 'ArrowLeft' ? (start !== end ? start : Math.max(0, start - 1))
    : key === 'ArrowRight' ? (start !== end ? end : Math.min(length, end + 1))
    : key === 'Home' ? 0
    : key === 'End' ? length
    : null
  if (at === null) return false
  setFieldSelection(field, at, at)
  return true
}
