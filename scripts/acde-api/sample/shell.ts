/// <reference types="@acde/api/shell" />
import type { NativeWindow, ShellModules } from '@acde/api/shell'
import { fs } from 'acde:fs'
import { windows } from 'acde:windows'

export function titles(): string[] {
  return windows.list().map((window: NativeWindow) => window.title ?? `window ${window.id}`)
}

export const roots: ShellModules['fs']['roots'] = () => fs.roots()
