import { DOMException } from '../core/exception'
import { RemoteWindow, type Peer } from './iframe/remote'

export interface OpenedPeer extends Peer {
  close(): void
  navigate(url: string, replace: boolean): void
}

type Go = (url: string, replace: boolean) => void

export const SEVERED: OpenedPeer = {
  send: () => {},
  origin: () => 'null',
  open: () => false,
  focus: () => {},
  up: () => null,
  close: () => {},
  navigate: () => {},
}

function blocked(what: string): DOMException {
  return new DOMException(`Failed to read a named property '${what}' from 'Location': Blocked a frame from accessing a window in another agent cluster.`, 'SecurityError')
}

export class RemoteLocation {
  readonly #go: Go

  constructor(go: Go) {
    this.#go = go
  }

  get href(): string {
    throw blocked('href')
  }
  set href(value: string) {
    this.#go(String(value), false)
  }
  assign(url: string): void {
    this.#go(String(url), false)
  }
  replace(url: string): void {
    this.#go(String(url), true)
  }
}

export class OpenedWindow extends RemoteWindow {
  readonly #peer: OpenedPeer
  readonly #opener: unknown
  readonly #location: RemoteLocation

  constructor(peer: OpenedPeer, opener: unknown, resolve: (url: string) => string) {
    super(peer)
    this.#peer = peer
    this.#opener = opener
    this.#location = new RemoteLocation((url, replace) => peer.navigate(resolve(url), replace))
  }

  get location(): RemoteLocation {
    return this.#location
  }
  set location(url: string) {
    this.#location.href = url
  }

  override get parent(): OpenedWindow {
    return this
  }

  override get top(): OpenedWindow {
    return this
  }

  get opener(): unknown {
    return this.#opener
  }

  close(): void {
    this.#peer.close()
  }
}

const SEPARATORS = new Set(['\t', '\n', '\f', '\r', ' ', '=', ','])
const NAMES: Readonly<Record<string, string>> = { screenx: 'left', screeny: 'top', innerwidth: 'width', innerheight: 'height' }

export function tokenizeFeatures(features: string): Map<string, string> {
  const tokens = new Map<string, string>()
  const separator = (at: number) => at < features.length && SEPARATORS.has(features[at]!)
  let at = 0
  while (at < features.length) {
    while (separator(at)) at++
    let name = ''
    while (at < features.length && !separator(at)) name += features[at++]
    name = name.toLowerCase()
    name = NAMES[name] ?? name
    while (at < features.length && features[at] !== '=') {
      if (features[at] === ',' || !separator(at)) break
      at++
    }
    let value = ''
    if (separator(at)) {
      while (separator(at) && features[at] !== ',') at++
      while (at < features.length && !separator(at)) value += features[at++]
      value = value.toLowerCase()
    }
    if (name) tokens.set(name, value)
  }
  return tokens
}

function booleanFeature(value: string): boolean {
  if (value === '' || value === 'yes' || value === 'true') return true
  const integer = /^[\t\n\f\r ]*([+-]?\d+)/.exec(value)
  return integer ? Number(integer[1]) !== 0 : false
}

export function featureSet(tokens: ReadonlyMap<string, string>, name: string): boolean {
  const value = tokens.get(name)
  return value === undefined ? false : booleanFeature(value)
}

export function noopenerOf(features: string): boolean {
  const tokens = tokenizeFeatures(features)
  return featureSet(tokens, 'noopener') || featureSet(tokens, 'noreferrer')
}
