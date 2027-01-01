// @vitest-environment jsdom
import { describe, expect, it } from 'vitest'
import {
  type ChatPanel,
  isSharedScreen,
  MAX_CHATS_WITH_PANELS,
  parseChatPanels,
  withPanelOpened,
} from './chat-panels'
import fixtures from './chat-panels.fixtures.json'
import { paneTabsOf, withPaneTabClosed } from './pane-tabs'
import { registerExtPage } from './ui-slots'
import type { OpenDirection } from './workspace-tabs'

/** What both sides do with the layout document. The ADE worker runs the same
    cases (`ade/src/functions/chat_panels.rs`). */

const stored = (panels: unknown) =>
  parseChatPanels({ chatPanels: { c: { at: 1, panels } } })

/** The page `screen` closed in the panel that has it. */
function closed(panel: ChatPanel, screen: string): ChatPanel[] {
  const { tabs, ...rest } = panel
  const drawn = {
    id: 'tab',
    columns: 1,
    screens: [panel.screen],
    paneIds: [panel.id],
    ...(tabs ? { paneTabs: { [panel.id]: tabs } } : {}),
  }
  const page = paneTabsOf(drawn, panel.id).find((tab) => tab.screen === screen)
  if (!page) return [panel]
  const after = withPaneTabClosed(drawn, panel.id, page.id)
  if (!after) return []
  const left = after.paneTabs?.[panel.id]
  return [
    {
      ...rest,
      screen: after.screens[0] ?? '',
      ...(left ? { tabs: left } : {}),
    },
  ]
}

describe('chats’ panels in the layout document', () => {
  it.each(fixtures.read)('read: $name', ({ panels, expect: wanted }) => {
    expect(stored(panels).c?.panels ?? []).toEqual(wanted)
  })

  it.each(fixtures.open)(
    'open: $name',
    ({ panels, screen, side, expect: wanted }) => {
      const after = withPanelOpened(
        stored(panels),
        'c',
        screen,
        'new',
        side as OpenDirection,
      )
      expect(after.c.panels).toEqual(wanted)
    },
  )

  it.each(fixtures.close)(
    'close: $name',
    ({ panels, screen, expect: wanted }) => {
      const before = stored(panels).c.panels
      expect(before.flatMap((panel) => closed(panel, screen))).toEqual(wanted)
    },
  )

  it.each(fixtures.owners)('whose: %o', ({ screen, says, chats }) => {
    const unregister = says
      ? registerExtPage({
          id: screen.replace('ext:', ''),
          title: screen,
          scope: 'test',
          path: 'test',
          belongsTo: says as 'chat' | 'workspace',
          render: () => null,
        })
      : undefined
    expect(!isSharedScreen(screen)).toBe(chats)
    unregister?.()
  })

  it('as many chats are remembered', () => {
    expect(MAX_CHATS_WITH_PANELS).toBe(fixtures.maxChats)
  })
})
