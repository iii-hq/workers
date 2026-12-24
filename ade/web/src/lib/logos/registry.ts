import { BLACK_WHITE, type Logo } from './types'

/**
 * The ACP registry's logos (github.com/agentclientprotocol/registry, see
 * `ade/NOTICE`), by registry id. They ship with the console: it never asks
 * the registry for one. Every one is a single-colour drawing by the
 * registry's own rule.
 */
const FILES = import.meta.glob<string>(
  '../../assets/logos/acp-registry/*.svg',
  { query: '?raw', import: 'default', eager: true },
)

export const REGISTRY_LOGOS: Record<string, Logo> = Object.fromEntries(
  Object.entries(FILES).map(([path, svg]) => [
    path.slice(path.lastIndexOf('/') + 1, -'.svg'.length),
    { svg, fill: BLACK_WHITE },
  ]),
)
