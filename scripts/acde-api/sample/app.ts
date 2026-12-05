/// <reference types="@acde/api/app" />
import type { AppManifest, PackageManifest, ServiceContext } from '@acde/api/app'
import { capabilities } from 'acde:capabilities'
import { fs } from 'acde:fs'
import self from 'acde:window'

export const app: AppManifest = { id: 'notes', label: 'Notes', icon: 'accessories-text-editor', entry: '/index.html' }

export const pkg: PackageManifest = { apiLevel: 1, apps: [app] }

export async function firstText(root: string): Promise<string | null> {
  const listing = await fs.list(root)
  const first = listing.entries.find((entry) => entry.kind === 'file')
  if (!first) return null
  const { text } = await fs.readText(root, `${listing.path}/${first.name}`)
  self.setTitle(first.name)
  return text
}

export function logTo(context: ServiceContext): void {
  context.log(`service ${context.name} of ${context.package}`)
}

export const known = capabilities
