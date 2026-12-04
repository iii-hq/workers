/**
 * The agent marks: one Iconly "Light" icon per harness `SubagentIcon` token
 * (plus the two bundled orchestration profiles), licensed through the
 * team's Iconly Pro plan. One family, one 24-unit grid, one 1.5 stroke
 * with round caps and joins, so a profile keeps the same face in the
 * composer's agent picker, the chat's spawn rows, the sidebar and the
 * Directory.
 *
 * Plain `createElement`, no JSX and no ids, filters or gradients: the module
 * bundles into any worker UI (`@iii-dev/console-ui/agent-symbol`) and into
 * the console itself. Colour comes from `currentColor`.
 */

import { createElement, forwardRef } from 'react'

/** Path data per mark (Iconly id in the comment). */
export const AGENT_SYMBOL_PATHS = Object.freeze({
  // Bot (6314): the general-purpose agent, and the fallback for a profile
  // that picked no glyph.
  agent: [
    'M9.12273 7.51172H14.8779C16.89 7.51172 18.1412 8.93129 18.1412 10.9414V14.9092C18.1412 16.9194 16.89 18.339 14.8769 18.339H9.12273C7.11159 18.339 5.85938 16.9194 5.85938 14.9092V10.9414C5.85938 8.93129 7.11743 7.51172 9.12273 7.51172Z',
    'M10.6465 14.5234C11.5484 14.9175 12.4504 14.9175 13.3523 14.5234',
    'M14.207 11.01V11',
    'M9.79297 11.01V11',
    'M5.85955 11H5.62409C4.61025 11 3.78809 11.8212 3.78809 12.835C3.78809 13.8489 4.61025 14.671 5.62409 14.671H5.85955',
    'M18.1406 11H18.3771C19.3909 11 20.2121 11.8212 20.2121 12.835C20.2121 13.8489 19.3909 14.671 18.3771 14.671H18.1406',
    'M13.235 4.2347C13.235 3.55265 12.6824 3 12.0003 3C11.3183 3 10.7656 3.55265 10.7656 4.2347C10.7656 4.91676 11.3183 5.46949 12.0004 5.46949C12.6824 5.46949 13.235 4.91676 13.235 4.2347Z',
    'M12 7.51005V5.46875',
    'M8.6582 21H15.3435',
  ],
  // Code (6322)
  code: [
    'M7.78313 3H16.2178C19.1659 3 21 5.08119 21 8.02638V15.9736C21 18.9198 19.1659 21 16.2169 21H7.78313C4.83503 21 3 18.9198 3 15.9736V8.02638C3 5.08119 4.84378 3 7.78313 3Z',
    'M9.93847 9.35156L7.28906 12.001L9.93847 14.6504',
    'M14.0635 9.35156L16.7129 12.001L14.0635 14.6504',
  ],
  // Search (428), drawn in a frame offset by (2, 2)
  search: ['M18.755 9.767a8.989 8.989 0 1 1-17.977 0 8.989 8.989 0 0 1 17.977 0Z', 'M16.018 16.485 19.542 20'],
  // Terminal (6369)
  terminal: [
    'M7.78313 3H16.2178C19.1659 3 21 5.08119 21 8.02638V15.9736C21 18.9198 19.1659 21 16.2169 21H7.78313C4.83503 21 3 18.9198 3 15.9736V8.02638C3 5.08119 4.84378 3 7.78313 3Z',
    'M12.7188 15.1914H16.023',
    'M7.97852 9.87109L10.3506 12.2432L7.97852 14.6153',
  ],
  // Database (5236)
  database: [
    'M4.42188 6V11.9997C4.42188 11.9997 4.42188 14.9994 12.0005 14.9994C19.5792 14.9994 19.5792 11.9997 19.5792 11.9997V6',
    'M4.42188 12V17.9996C4.42188 17.9996 4.42188 21.0004 12.0005 21.0004C19.5792 21.0004 19.5792 17.9996 19.5792 17.9996V12',
    'M19.579 6.019a7.579 3.019 0 1 1-15.157 0 7.579 3.019 0 0 1 15.157 0Z',
  ],
  // Chemistry flask (37822)
  test: [
    'M4.71252 14.3967C4.70194 14.3967 4.70194 14.3872 4.69135 14.3872M3.61484 15.9695C5.03578 13.9196 6.51178 11.7925 7.39272 10.5155C7.65742 10.1322 7.79719 9.67906 7.79719 9.21212V3.85024C7.79719 3.38118 8.17837 3 8.64742 3H15.3286C15.7977 3 16.1788 3.38118 16.1788 3.85024V9.20576C16.1788 9.67588 16.3186 10.1291 16.5865 10.5155C17.3107 11.5574 18.8852 13.8222 20.3855 15.9865C21.8562 18.1062 20.3347 21.0042 17.7544 21L6.23437 20.982C3.65931 20.9778 2.14731 18.0851 3.61484 15.9695Z',
    'M18.4195 13.1554C16.9679 12.9966 15.1139 13.2296 12.7728 14.1507C8.85305 15.6977 6.31082 15.3271 4.71094 14.3943',
  ],
  // Shield Done (431), drawn in a frame offset by (3.5, 2)
  review: [
    'M8.4845,19.606 C8.4845,19.606 16.1565,17.283 16.1565,10.879 C16.1565,4.474 16.4345,3.974 15.8195,3.358 C15.2035,2.742 9.4905,0.75 8.4845,0.75 C7.4785,0.75 1.7655,2.742 1.1505,3.358 C0.5345,3.974 0.8125,4.474 0.8125,10.879 C0.8125,17.283 8.4845,19.606 8.4845,19.606 Z',
    'M5.886 9.875 7.778 11.77 11.676 7.87',
  ],
  // Document (394), drawn in a frame offset by (3, 2)
  docs: [
    'M12.716 14.223H5.496',
    'M12.716 10.037H5.496',
    'M8.251 5.86H5.496',
    'M12.9086,0.7498 C12.9086,0.7498 5.2316,0.7538 5.2196,0.7538 C2.4596,0.7708 0.7506,2.5868 0.7506,5.3568 L0.7506,14.5528 C0.7506,17.3368 2.4726,19.1598 5.2566,19.1598 C5.2566,19.1598 12.9326,19.1568 12.9456,19.1568 C15.7056,19.1398 17.4156,17.3228 17.4156,14.5528 L17.4156,5.3568 C17.4156,2.5728 15.6926,0.7498 12.9086,0.7498 Z',
  ],
  // Pen (56700)
  design: [
    'M5.66668 17.9359C5.83765 18.586 6.43925 19.0276 7.10942 18.9965C8.85571 18.916 10.4722 18.0502 11.5071 16.6413L17.354 8.84701C18.3496 7.49204 18.058 5.58667 16.7039 4.59193C15.349 3.59536 13.4436 3.88702 12.4479 5.24199L6.60108 13.0353C5.56611 14.4443 5.22234 16.2454 5.66668 17.9359Z',
    'M6.15834 18.6855L5.18555 20.0012',
    'M17.5727 8.59766L18.0929 9.01823C18.8856 9.59605 19.0502 10.7115 18.4723 11.5033L15.6719 15.1622',
    'M9.96484 8.59766L14.7987 12.2621',
  ],
  // Layers (56649): the Deepwork profile
  deepwork: [
    'M17.4201 9.92147L19.0601 10.8086L19.4606 11.0336C20.3137 11.5129 20.3137 12.7486 19.4606 13.2279L14.0276 16.2803C12.7676 16.9882 11.2332 16.9882 9.97318 16.2803L4.54022 13.2279C3.68711 12.7486 3.68711 11.5129 4.54022 11.0336L4.94065 10.8086L6.53682 9.89453',
    'M17.4898 14.334L19.3014 15.2552C20.1981 15.7066 20.2269 16.9843 19.3514 17.4762L14.027 20.4676C12.767 21.1755 11.2326 21.1755 9.97256 20.4676L4.72579 17.5198C3.83533 17.0195 3.8844 15.7135 4.80985 15.2824L6.6348 14.4042',
    'M9.97318 3.53094L4.54022 6.58334C3.68711 7.06264 3.68711 8.29834 4.54022 8.77765L9.97318 11.8301C11.2332 12.538 12.7676 12.538 14.0276 11.8301L19.4606 8.77765C20.3137 8.29834 20.3137 7.06265 19.4606 6.58334L14.0276 3.53094C12.7676 2.82302 11.2332 2.82302 9.97318 3.53094Z',
  ],
  // Git fork (6350): the Workflow profile
  workflow: [
    'M6.47266 9.21484V10.3002C6.47266 11.4263 7.38594 12.3396 8.51199 12.3396H15.5009C16.6269 12.3396 17.5402 11.4263 17.5402 10.3002V9.21484',
    'M12.0059 12.3477V14.8021',
    'M8.94352 6.7452C8.94352 8.10994 7.8365 9.21696 6.47176 9.21696C5.10702 9.21696 4 8.10994 4 6.7452C4 5.38045 5.10702 4.27344 6.47176 4.27344C7.8365 4.27344 8.94352 5.38045 8.94352 6.7452Z',
    'M20.0002 6.7452C20.0002 8.10994 18.8931 9.21696 17.5284 9.21696C16.1637 9.21696 15.0566 8.10994 15.0566 6.7452C15.0566 5.38045 16.1637 4.27344 17.5284 4.27344C18.8931 4.27344 20.0002 5.38045 20.0002 6.7452Z',
    'M14.4787 17.253C14.4787 18.6178 13.3717 19.7248 12.0069 19.7248C10.6422 19.7248 9.53516 18.6178 9.53516 17.253C9.53516 15.8883 10.6422 14.7812 12.0069 14.7812C13.3717 14.7812 14.4787 15.8883 14.4787 17.253Z',
  ],
})

/** Marks drawn in a translated frame (Iconly's grouped exports). */
const FRAME_OFFSET = Object.freeze({
  search: 'translate(2 2)',
  review: 'translate(3.5 2)',
  docs: 'translate(3 2)',
})

/** Every token the picker offers, in picker order, with its label. */
export const AGENT_SYMBOL_OPTIONS = Object.freeze([
  { token: 'agent', label: 'Agent' },
  { token: 'code', label: 'Code' },
  { token: 'search', label: 'Research' },
  { token: 'terminal', label: 'Terminal' },
  { token: 'database', label: 'Data' },
  { token: 'test', label: 'Testing' },
  { token: 'review', label: 'Review' },
  { token: 'docs', label: 'Writing' },
  { token: 'design', label: 'Design' },
])

/**
 * Which mark a profile shows: its `icon` token when it set one, else the
 * bundled orchestration profiles' own marks, else the bot.
 */
export function agentSymbolKey(icon, profileId) {
  if (icon && icon !== 'agent' && Object.hasOwn(AGENT_SYMBOL_PATHS, icon)) return icon
  if (profileId === 'deepwork' || profileId === 'workflow') return profileId
  return 'agent'
}

/**
 * One mark, with a Lucide-shaped API (`size`, `strokeWidth`, `className`,
 * `color`, aria props) so it slots into every place a Lucide icon did.
 */
export const AgentSymbol = forwardRef(function AgentSymbol(
  { icon, profileId, size = 24, strokeWidth = 1.5, color, className, ...rest },
  ref,
) {
  const key = agentSymbolKey(icon, profileId)
  const paths = AGENT_SYMBOL_PATHS[key].map((d, index) => createElement('path', { d, key: index }))
  const offset = FRAME_OFFSET[key]
  return createElement(
    'svg',
    {
      ref,
      width: size,
      height: size,
      viewBox: '0 0 24 24',
      fill: 'none',
      stroke: 'currentColor',
      strokeWidth,
      strokeLinecap: 'round',
      strokeLinejoin: 'round',
      color,
      className,
      'data-agent-symbol': key,
      focusable: 'false',
      'aria-hidden': rest['aria-label'] ? undefined : true,
      ...rest,
    },
    offset ? createElement('g', { transform: offset }, paths) : paths,
  )
})
