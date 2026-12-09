import { fire } from '../core/event'
import { NONE, NodeType } from '../native'
import { LOCAL, noteMarkup, type Element } from './element'
import { InputEvent } from './events'
import { EDITING_HOST } from './focus'
import { disabledControl, fieldSelection, mutableControl, replaceFieldText, setFieldSelection, submitImplicitly, type TextField } from './forms'
import * as history from './history'
import type { HTMLElement } from './html'
import { Text } from './node'
import { getSelection, type Range } from './range'
import { dom, wrap, inner, idOf } from './realm'

export { disabledControl, readOnlyControl } from './forms'

const TEXT_TYPES = new Set(['text', 'search', 'url', 'email', 'password', 'tel', 'number'])

export function textField(target: Element): TextField | null {
  if (target[LOCAL] === 'textarea') return target as unknown as TextField
  if (target[LOCAL] !== 'input') return null
  return TEXT_TYPES.has((target as unknown as { type: string }).type) ? (target as unknown as TextField) : null
}

export function editable(target: Element): boolean {
  return !!inner((target as HTMLElement), 'isContentEditable') || dom.closest(idOf(target), EDITING_HOST) !== NONE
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

function beforeInput(target: Element, inputType: string, data: string | null): boolean {
  const composing = inputType === 'insertCompositionText'
  return fire(target, new InputEvent('beforeinput', { bubbles: true, cancelable: !composing, composed: true, inputType, data, isComposing: composing })) || composing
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

function editRange(target: Element, inputType: string, data: string | null, before: boolean, change: (range: Range) => void): boolean {
  if (!editable(target)) return false
  const selection = getSelection()
  if (selection.rangeCount === 0) return false
  if (before && !beforeInput(target, inputType, data)) return true
  change(selection.getRangeAt(0))
  afterInput(target, inputType, data)
  return true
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
  return editRange(target, inputType, dataOf(inputType, text), before, (range) => {
    const selection = getSelection()
    range.deleteContents()
    const container = range.startContainer
    if (!text) return void selection.collapse(container, range.startOffset)
    if (inner(container, 'nodeType') === NodeType.Text) {
      const at = range.startOffset
      ;(container as Text).insertData(at, text)
      selection.collapse(container, at + text.length)
    } else {
      const node = new Text(text)
      range.insertNode(node)
      selection.collapse(node, text.length)
    }
  })
}

export function insertHTML(target: Element, html: string, before = true): boolean {
  if (textField(target)) return insertText(target, html, 'insertText', before)
  return editRange(target, 'insertHTML', html, before, (range) => {
    range.deleteContents()
    noteMarkup(html)
    const fragment = range.createContextualFragment(html)
    const last = fragment.lastChild
    range.insertNode(fragment)
    const parent = last && inner(last, 'parentNode')
    if (last && parent) getSelection().collapse(parent, dom.childNodes(idOf(parent)).indexOf(idOf(last)) + 1)
  })
}

export function deleteText(target: Element, forward: boolean, before = true): boolean {
  const inputType = forward ? 'deleteContentForward' : 'deleteContentBackward'
  const field = textField(target)
  if (field) {
    if (!mutableControl(field)) return false
    const { start, end } = fieldSelection(field)
    const length = field.value.length
    if (start !== end) replaceField(field, '', start, end, inputType, before)
    else if (forward ? end < length : start > 0) replaceField(field, '', forward ? start : start - 1, forward ? start + 1 : start, inputType, before)
    return true
  }
  if (!editable(target)) return false
  const selection = getSelection()
  if (selection.rangeCount === 0) return false
  const range = selection.getRangeAt(0)
  if (!range.collapsed) return editRange(target, inputType, null, before, (r) => {
    r.deleteContents()
    selection.collapse(r.startContainer, r.startOffset)
  })
  const node = range.startContainer
  if (inner(node, 'nodeType') !== NodeType.Text) return true
  const from = forward ? range.startOffset : range.startOffset - 1
  if (from < 0 || from >= (node as Text).length) return true
  return editRange(target, inputType, null, before, () => {
    ;(node as Text).deleteData(from, 1)
    selection.collapse(node, from)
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
  getSelection().selectAllChildren(wrap<Element>(dom.closest(idOf(target), '[contenteditable]:not([contenteditable="false" i])')) ?? target)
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
  else if (!field) return false
  else if (ctrl && lower === 'z') void (shift ? redo(target) : undo(target))
  else if (ctrl && lower === 'y' && !shift) redo(target)
  else if (key === 'Enter' && field[LOCAL] === 'textarea') insertText(target, '\n', 'insertLineBreak')
  else if (key === 'Enter') submitImplicitly(field)
  else return moveCaret(field, key)
  return true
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
