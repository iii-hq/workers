/**
 * What the build's `shortChildren` writes instead of the getters JSX makes
 * of a component's props.
 *
 * A module of its own: a bundle that doesn't ask for it is the same to the
 * byte, since esbuild gives its short names by the letters of all it reads,
 * what nobody uses too.
 */

import { createComponent } from './renderer'
import type { AnyNode } from './runtime/tree'

/**
 * For `createComponent(C, { a, get children() { return x } })`: the same
 * getter, read as often, on the same object.
 */
export const createParent = <T extends object>(
  component: (props: T) => AnyNode,
  props: object,
  children: () => unknown,
): AnyNode =>
  createComponent(
    component,
    Object.defineProperty(props, 'children', { get: children, enumerable: true, configurable: true }) as T,
  )

/**
 * `createGetters(C, { a: () => x }, { b })` for
 * `createComponent(C, { b, get a() { return x } })`: the same getters; their
 * names come after the plain ones.
 */
export function createGetters<T extends object>(
  component: (props: T) => AnyNode,
  getters: Readonly<Record<string, () => unknown>>,
  props: object = {},
): AnyNode {
  for (const name in getters)
    Object.defineProperty(props, name, { get: getters[name], enumerable: true, configurable: true })
  return createComponent(component, props as T)
}
