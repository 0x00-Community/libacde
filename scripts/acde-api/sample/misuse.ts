/// <reference types="@acde/api/app" />
import type { AppManifest } from '@acde/api/app'
import { fs } from 'acde:fs'
import { windows } from 'acde:windows'

export const label: AppManifest['label'] = 42

export const text = fs.readText('home')

export const open = windows
