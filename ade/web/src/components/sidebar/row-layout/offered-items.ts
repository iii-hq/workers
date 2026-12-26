import {
  DEFAULT_SIDEBAR_ROW_LAYOUT,
  findSidebarRowToken,
  isDefaultSidebarRowLayout,
  moveSidebarRowToken,
  NOT_OFFERED,
  offeredSidebarRowLayout,
  SIDEBAR_ROW_LINES,
  type SidebarRowLayout,
  type SidebarRowLine,
  type SidebarRowToken,
} from '@/lib/sidebar-row-layout'

/**
 * `moveSidebarRowToken` with `index` counted as the editor shows the line.
 * The items it does not offer stay in the layout, where they were.
 */
export function moveOfferedSidebarRowToken(
  layout: SidebarRowLayout,
  key: string,
  line: SidebarRowLine,
  index: number,
): SidebarRowLayout {
  const rest = layout[line].filter((token) => token.key !== key)
  const next = rest.filter((token) => !NOT_OFFERED.has(token.id))[
    Math.max(0, index)
  ]
  return moveSidebarRowToken(
    layout,
    key,
    line,
    next ? rest.indexOf(next) : rest.length,
  )
}

/**
 * The default itself for a layout that shows as the default. Moving an item
 * away and back can leave it on the other side of one that is not offered,
 * which nobody could see or put right.
 */
export function settledSidebarRowLayout(
  layout: SidebarRowLayout,
): SidebarRowLayout {
  if (!isDefaultSidebarRowLayout(layout)) {
    const standard = DEFAULT_SIDEBAR_ROW_LAYOUT
    const same = (a: SidebarRowToken, b: SidebarRowToken | undefined) =>
      a.id === b?.id && a.form === b.form
    const shown = offeredSidebarRowLayout(layout)
    const standardShown = offeredSidebarRowLayout(standard)
    const looksDefault =
      shown.keepLines.length === standardShown.keepLines.length &&
      SIDEBAR_ROW_LINES.every(
        (line) =>
          shown[line].length === standardShown[line].length &&
          shown[line].every((token, i) => same(token, standardShown[line][i])),
      ) &&
      [...NOT_OFFERED].every((id) => {
        const own = findSidebarRowToken(layout, id)
        const theirs = findSidebarRowToken(standard, id)
        return (
          own?.line === theirs?.line && own?.token.form === theirs?.token.form
        )
      })
    if (!looksDefault) return layout
  }
  return DEFAULT_SIDEBAR_ROW_LAYOUT
}
