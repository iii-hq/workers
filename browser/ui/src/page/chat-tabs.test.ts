import { describe, expect, it } from 'vitest'
import {
  type ChatPick,
  type ChatPicks,
  chatTabs,
  choose,
  elsewhereNote,
  heldTab,
  MAX_PICKS,
  neighbourOf,
  opensFirstTab,
  pickOf,
  readPicks,
  showAllTabs,
  UNKNOWN_CHAT,
  withPick,
} from './chat-tabs'

const tab = (session_id: string, conversation_id?: string) => ({ session_id, conversation_id })
const NONE: ChatPick = { tab: null, own: null, all: false }
const ids = (tabs: { session_id: string }[]) => tabs.map((t) => t.session_id)

// b1 and b4 are chat A's, b2 is chat B's, b3 was opened outside a chat.
const TABS = [tab('b1', 'A'), tab('b2', 'B'), tab('b3'), tab('b4', 'A')]

describe('the strip', () => {
  it("shows the chat's own tabs and counts the rest", () => {
    const shown = chatTabs(TABS, 'A', NONE)
    expect(ids(shown.strip)).toEqual(['b1', 'b4'])
    expect(shown).toMatchObject({ view: 'chat', ownCount: 2, otherCount: 2, selectedId: 'b1' })
  })

  it('shows all of them after "All tabs", the own ones first, on the same tab', () => {
    const pick = showAllTabs({ ...NONE, tab: 'b4', own: 'b4' }, true, TABS, 'A')
    const shown = chatTabs(TABS, 'A', pick)
    expect(ids(shown.strip)).toEqual(['b1', 'b4', 'b2', 'b3'])
    expect(shown).toMatchObject({ view: 'all', selectedId: 'b4', elsewhere: false })
  })

  it('says whose a tab is that is not the chat’s', () => {
    expect(TABS.map((t) => elsewhereNote(t, 'A'))).toEqual([
      null,
      'From another chat',
      'Not opened from a chat',
      null,
    ])
  })
})

describe('the selected tab', () => {
  it('is never one of another chat by itself', () => {
    for (const chat of ['C', UNKNOWN_CHAT]) {
      const shown = chatTabs(TABS, chat, NONE)
      expect(shown).toMatchObject({ strip: [], selected: null, selectedId: null, view: 'chat' })
    }
    // Not after its own tab closed, and not with "All tabs" open either.
    const others = [tab('b2', 'B'), tab('b3')]
    expect(chatTabs(others, 'A', { tab: 'b1', own: 'b1', all: true }).selected).toBeNull()
  })

  it('may be another chat’s once chosen, and the page knows', () => {
    // From the strip, or by a caller that names a tab the list has no news of.
    for (const known of [TABS, []]) {
      const pick = choose(NONE, 'b2', known, 'A')
      const shown = chatTabs(TABS, 'A', pick)
      expect(shown).toMatchObject({ selectedId: 'b2', elsewhere: true, view: 'all' })
    }
  })

  it('one click back finds the tab of the chat they were on', () => {
    const onOwn = choose(NONE, 'b4', TABS, 'A')
    const onOther = choose(choose(onOwn, 'b2', TABS, 'A'), 'b3', TABS, 'A')
    const back = chatTabs(TABS, 'A', showAllTabs(onOther, false, TABS, 'A'))
    expect(back).toMatchObject({ view: 'chat', selectedId: 'b4', elsewhere: false })
    // Without having left it, it stays.
    const opened = showAllTabs(choose(NONE, 'b4', [], 'A'), true, TABS, 'A')
    expect(chatTabs(TABS, 'A', showAllTabs(opened, false, TABS, 'A')).selectedId).toBe('b4')
  })

  it('is held while the list does not have the tab just opened', () => {
    const pick = choose(NONE, 'b5', TABS, 'A')
    expect(chatTabs(TABS, 'A', pick, 'b5')).toMatchObject({ selectedId: 'b5', selected: null })
    const listed = [...TABS, tab('b5', 'A')]
    expect(chatTabs(listed, 'A', pick, 'b5').selected?.session_id).toBe('b5')
    // A named tab that is gone is not waited for.
    expect(chatTabs(TABS, 'A', pick).selectedId).toBe('b1')
  })
})

describe('a tab the list does not have yet', () => {
  it('is held until the next answer when a caller named it', () => {
    const named = { id: 'b9', known: TABS }
    expect(heldTab(named, TABS)).toBe('b9')
    const pick = choose(NONE, 'b9', TABS, 'A')
    // Not the chat's first tab meanwhile, which would wake it.
    expect(chatTabs(TABS, 'A', pick, heldTab(named, TABS)).selected).toBeNull()
    // The next answer has it, or it is not there.
    const listed = [...TABS, tab('b9', 'A')]
    expect(heldTab(named, listed)).toBeNull()
    expect(chatTabs(listed, 'A', pick).selectedId).toBe('b9')
    const without = [...TABS]
    expect(chatTabs(without, 'A', pick, heldTab(named, without)).selectedId).toBe('b1')
  })

  it('is held for as long as it takes when the page opened it', () => {
    expect(heldTab({ id: 'b9' }, TABS)).toBe('b9')
    expect(heldTab({ id: 'b9' }, [...TABS])).toBe('b9')
    expect(heldTab(null, TABS)).toBeNull()
  })
})

describe('closing the selected tab', () => {
  const close = (chat: string, pick: ChatPick, id: string) => {
    const { strip } = chatTabs(TABS, chat, pick)
    const next = choose(pick, neighbourOf(strip, id, chat), TABS, chat)
    return chatTabs(TABS, chat, next, null, id)
  }

  it('lands on a neighbour in the same view', () => {
    expect(close('A', { ...NONE, tab: 'b1', own: 'b1' }, 'b1').selectedId).toBe('b4')
    // b2 stands between them in the worker's list, but not in this strip.
    expect(close('A', { ...NONE, tab: 'b4', own: 'b4' }, 'b4').selectedId).toBe('b1')
    expect(close('A', { tab: 'b2', own: 'b1', all: true }, 'b2').selectedId).toBe('b3')
  })

  it("never hands one of the chat's own over to another chat's, all shown or not", () => {
    const pick = { tab: 'b4', own: 'b4', all: true }
    expect(close('A', pick, 'b4')).toMatchObject({ selectedId: 'b1', view: 'all' })
    // The chat's only tab: b3 stands beside it in the strip.
    const only = close('B', { tab: 'b2', own: 'b2', all: true }, 'b2')
    expect(only).toMatchObject({ selected: null, selectedId: null, view: 'all' })
  })

  it('leaves the empty page after the last one, though it is still listed', () => {
    expect(close('B', { ...NONE, tab: 'b2', own: 'b2' }, 'b2').selected).toBeNull()
  })
})

describe('the picks', () => {
  it('are remembered per chat', () => {
    let picks: ChatPicks = {}
    const go = (chat: string, id: string) => {
      picks = withPick(picks, chat, choose(pickOf(picks, chat), id, TABS, chat))
    }
    go('A', 'b4')
    go('B', 'b2')
    picks = readPicks(JSON.parse(JSON.stringify(picks)))
    expect(chatTabs(TABS, 'A', pickOf(picks, 'A')).selectedId).toBe('b4')
    expect(chatTabs(TABS, 'B', pickOf(picks, 'B')).selectedId).toBe('b2')
  })

  it('forget the oldest chat past the cap', () => {
    let picks: ChatPicks = {}
    for (let i = 0; i <= MAX_PICKS; i += 1) picks = withPick(picks, `chat-${i}`, NONE)
    expect(Object.keys(picks)).toHaveLength(MAX_PICKS)
    expect(picks['chat-0']).toBeUndefined()
  })

  it('read what an earlier version stored, and drop what is no pick', () => {
    expect(pickOf(readPicks('b3'), null).tab).toBe('b3')
    expect(readPicks({ A: { tab: 1 }, B: NONE })).toEqual({ B: NONE })
    expect(readPicks(null)).toEqual({})
    expect(pickOf({}, 'constructor')).toEqual(NONE)
  })
})

describe('a page without a chat', () => {
  it('works as before: every tab, the first one selected', () => {
    const shown = chatTabs(TABS, null, NONE)
    expect(ids(shown.strip)).toEqual(['b1', 'b2', 'b3', 'b4'])
    expect(shown).toMatchObject({ selectedId: 'b1', elsewhere: false, otherCount: 0 })
    expect(TABS.map((t) => elsewhereNote(t, null))).toEqual([null, null, null, null])
  })

  it('is the only one that opens a first tab by itself', () => {
    expect(opensFirstTab(null, 0)).toBe(true)
    expect(opensFirstTab(null, 1)).toBe(false)
    expect(opensFirstTab('A', 0)).toBe(false)
    expect(opensFirstTab(UNKNOWN_CHAT, 0)).toBe(false)
  })
})
