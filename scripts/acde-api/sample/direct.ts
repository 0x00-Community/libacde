import type { AcdeModules, InspectNode, PackageManifest } from '@dopame/acde-api'
import { fs } from 'acde:fs'
import { icons } from 'acde:icons'
import { lock } from 'acde:lock'
import { services } from 'acde:services'
import { sounds } from 'acde:sounds'
import { windows } from 'acde:windows'

export function names(nodes: readonly InspectNode[]): string[] {
  return nodes.map((node) => node.name ?? node.role)
}

export const level = (pkg: PackageManifest): number => pkg.apiLevel ?? 0

export const open: AcdeModules['windows']['list'] = () => windows.list()

export const list = fs.list

export const shell: [AcdeModules['icons'], AcdeModules['lock'], AcdeModules['services'], AcdeModules['sounds']] = [icons, lock, services, sounds]
