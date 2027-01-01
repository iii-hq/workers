/**
 * Since which catalogue of the SDK there is what a widget uses. A widget asks
 * for what its own pieces need, so that an SDK with something newer in it
 * doesn't take from an app of before the widgets that use nothing of it.
 */

/** The catalogue of the messages in the Chat, which every widget may be. None asks for less. */
export const LEAST = 10

/**
 * What is of a later catalogue than `LEAST`, of the `components` that a widget may have and their `props`. `SINCE` is the
 * SDK's own record.
 */
export function laterOf({ SINCE, components }) {
  const all = Object.entries(components).flatMap(([name, { props }]) => [
    name,
    ...Object.keys(props).map((prop) => `${name}.${prop}`),
  ])
  return Object.fromEntries(all.filter((name) => SINCE[name] > LEAST).map((name) => [name, SINCE[name]]))
}
