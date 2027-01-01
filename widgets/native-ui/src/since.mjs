/**
 * Since which catalogue of the SDK there is what a widget uses. A widget asks
 * for what its own pieces need, so that an SDK with something newer in it
 * doesn't take from an app of before the widgets that use nothing of it.
 */

/** The catalogue of the messages in the Chat, which every widget may be. None asks for less. */
export const LEAST = 10

/**
 * What the SDK exports that no component is, and that an app of `LEAST` has all it needs for. The SDK writes down since
 * when only of components and their props: another counts as the SDK's own version, until it is here or in `LATER`.
 */
const EVERYWHERE = [
  'CATALOG_VERSION',
  'FEATURES',
  'ICONS',
  'IiiError',
  'SDK_VERSION',
  'WIDGET_SIZES',
  'createList',
  'itemHandler',
  'lastPerKey',
  'param',
  'parseUrl',
  'regionAround',
  'valueAt',
  'withValueAt',
]

/** Since which catalogue the others are there, by their name. */
const LATER = {}

/**
 * What is of a later catalogue than `LEAST`, of all that a widget may use: `components` with their `props`, and `others`,
 * what else the SDK itself exports. `SINCE` is the SDK's own record and `version` its catalogue.
 */
export function laterOf({ SINCE, version, components, others }) {
  const all = {}
  for (const [name, { props }] of Object.entries(components)) {
    all[name] = SINCE[name]
    for (const prop of Object.keys(props)) all[`${name}.${prop}`] = SINCE[`${name}.${prop}`]
  }
  for (const name of others) if (!EVERYWHERE.includes(name)) all[name] = LATER[name] ?? version
  return Object.fromEntries(Object.entries(all).filter(([, since]) => since > LEAST))
}
