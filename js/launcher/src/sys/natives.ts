import { natives, type SysNative } from '../../../page/src/sys/natives'

export function sys(): SysNative {
  const given = natives().sys
  if (!given) throw new Error('acde-launcher: this thread has no system natives (files, processes)')
  return given as SysNative
}
