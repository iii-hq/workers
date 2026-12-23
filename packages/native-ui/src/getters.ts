/**
 * What the build's `shortChildren` writes instead of the getters JSX makes
 * of a component's props: `createGetters(C, { a: () => x }, { b })` for
 * `createComponent(C, { b, get a() { return x } })`. The same getters, read
 * as often, on the same object; their names come after the plain ones.
 *
 * A module of its own: a bundle that doesn't ask for it is the same to the
 * byte, since esbuild gives its short names by the letters of what it reads.
 */

import { createComponent } from './renderer'
import type { AnyNode } from './runtime/tree'

export function createGetters<T extends object>(
  component: (props: T) => AnyNode,
  getters: Readonly<Record<string, () => unknown>>,
  props: object = {},
): AnyNode {
  for (const name in getters)
    Object.defineProperty(props, name, { get: getters[name], enumerable: true, configurable: true })
  return createComponent(component, props as T)
}
