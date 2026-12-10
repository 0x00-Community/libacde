import limits from '../acde-api/message-box.json' with { type: 'json' }

const range = ([min, max]: readonly number[]): readonly [number, number] => [min!, max!]

export const MESSAGE_BOX = {
  BUTTONS: range(limits.buttons),
  BUTTON_LABEL: range(limits.buttonLabel),
  CHECKBOXES: range(limits.checkboxes),
  CHECKBOX_LABEL: range(limits.checkboxLabel),
  TEXT_BYTES: limits.textBytes,
} as const
