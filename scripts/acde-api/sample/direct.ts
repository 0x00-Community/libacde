import type { AcdeModules, InspectNode, PackageManifest } from '@dopame/acde-api'
import { fs } from 'acde:fs'
import { windows } from 'acde:windows'

export function names(nodes: readonly InspectNode[]): string[] {
  return nodes.map((node) => node.name ?? node.role)
}

export const level = (pkg: PackageManifest): number => pkg.apiLevel ?? 0

export const open: AcdeModules['windows']['list'] = () => windows.list()

export const list = fs.list
