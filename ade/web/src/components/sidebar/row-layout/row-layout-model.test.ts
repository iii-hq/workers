import { describe, expect, it } from 'vitest'
import { rowActivity } from '@/lib/chat-row-activity'
import { rowStatus } from '@/lib/chat-row-status'
import {
  DEFAULT_SIDEBAR_ROW_LAYOUT,
  isDefaultSidebarRowLayout,
  offeredSidebarRowLayout,
  resolveSidebarRowLayout,
  type SidebarRowLayout,
  type SidebarRowLine,
  setSidebarRowTokenForm,
} from '@/lib/sidebar-row-layout'
import { type DragGeometry, dropTargetAt } from './drop-target'
import {
  moveOfferedSidebarRowToken,
  settledSidebarRowLayout,
} from './offered-items'
import {
  PREVIEW_HARNESSES,
  PREVIEW_PROJECTS,
  previewConversations,
  seededPreviewRandom,
} from './preview-conversations'

const ids = (layout: SidebarRowLayout, line: SidebarRowLine) =>
  layout[line].map((token) => token.id)

describe('items that are not offered', () => {
  it('are left out of what the editor shows', () => {
    const shown = offeredSidebarRowLayout(DEFAULT_SIDEBAR_ROW_LAYOUT)
    expect(ids(shown, 'bottom')).toEqual([
      'spacer',
      'subagents',
      'pullRequest',
      'issues',
      'agents',
    ])
  })

  it('stay in the layout, where they were, when something moves around them', () => {
    // "Second on the bottom line" is counted without the one before it.
    const moved = moveOfferedSidebarRowToken(
      DEFAULT_SIDEBAR_ROW_LAYOUT,
      'time',
      'bottom',
      1,
    )
    expect(ids(moved, 'bottom')).toEqual([
      'environment',
      'spacer',
      'terminals',
      'time',
      'subagents',
      'pullRequest',
      'issues',
      'agents',
    ])
    expect(ids(offeredSidebarRowLayout(moved), 'bottom')[1]).toBe('time')
  })

  it('keep a layout that names one, though the editor does not show it', () => {
    const own = resolveSidebarRowLayout({
      top: ['projectIcon', 'projectName', 'spacer', 'time'],
      middle: ['title', 'environment:compact'],
      bottom: ['spacer', 'agents'],
      hidden: ['terminals'],
    })
    expect(ids(offeredSidebarRowLayout(own), 'middle')).toEqual(['title'])
    const moved = moveOfferedSidebarRowToken(own, 'time', 'bottom', 0)
    expect(moved.middle).toEqual(own.middle)
    expect(settledSidebarRowLayout(moved)).toBe(moved)
  })

  it('do not keep a layout that shows as the default from being it', () => {
    const spacer = DEFAULT_SIDEBAR_ROW_LAYOUT.bottom[1].key
    const away = moveOfferedSidebarRowToken(
      DEFAULT_SIDEBAR_ROW_LAYOUT,
      spacer,
      'middle',
      0,
    )
    const back = moveOfferedSidebarRowToken(away, spacer, 'bottom', 0)
    expect(ids(back, 'bottom').slice(0, 3)).toEqual([
      'environment',
      'terminals',
      'spacer',
    ])
    expect(isDefaultSidebarRowLayout(settledSidebarRowLayout(back))).toBe(true)
    expect(settledSidebarRowLayout(away)).toBe(away)
  })

  it('keep a layout that places them otherwise', () => {
    const stored = resolveSidebarRowLayout({
      top: ['projectIcon', 'projectName', 'spacer', 'time'],
      middle: ['title'],
      bottom: ['spacer', 'subagents', 'pullRequest', 'issues', 'agents'],
      hidden: ['environment', 'terminals'],
    })
    expect(settledSidebarRowLayout(stored)).toBe(stored)
    const compact = setSidebarRowTokenForm(
      DEFAULT_SIDEBAR_ROW_LAYOUT,
      'environment',
      'compact',
    )
    expect(settledSidebarRowLayout(compact)).toBe(compact)
  })
})

describe('dropTargetAt', () => {
  const rect = (left: number, top: number, width: number, height: number) =>
    ({ left, top, width, height, bottom: top + height }) as DOMRect
  const geometry: DragGeometry = {
    origin: { x: 0, y: 0 },
    lines: [
      { line: 'top', rect: rect(0, 0, 300, 40) },
      { line: 'hidden', rect: rect(0, 50, 300, 80) },
    ],
    items: [
      { key: 'a', line: 'top', rect: rect(0, 10, 50, 20) },
      { key: 'b', line: 'top', rect: rect(60, 10, 50, 20) },
      { key: 'c', line: 'hidden', rect: rect(0, 60, 50, 20) },
      { key: 'd', line: 'hidden', rect: rect(0, 90, 50, 20) },
    ],
  }
  const at = (key: string, x: number, y: number) =>
    dropTargetAt(geometry, key, key === 'title' ? 'title' : 'time', { x, y })

  it('counts the other items before the pointer', () => {
    expect(at('x', 10, 20)).toEqual({ line: 'top', index: 0 })
    expect(at('x', 40, 20)).toEqual({ line: 'top', index: 1 })
    expect(at('x', 200, 20)).toEqual({ line: 'top', index: 2 })
    expect(at('a', 200, 20)).toEqual({ line: 'top', index: 1 })
  })

  it('counts whole rows above the pointer in a lane that wraps', () => {
    expect(at('x', 10, 95)).toEqual({ line: 'hidden', index: 1 })
  })

  it('is nowhere outside the lanes, and never Hidden for the title', () => {
    expect(at('x', 10, 400)).toBeNull()
    expect(at('title', 10, 95)).toBeNull()
  })
})

describe('previewConversations', () => {
  const now = 1_000_000_000

  it('shows every status the first time', () => {
    const chats = previewConversations({ now, random: null })
    const statuses = chats.map(({ conversation, finishedUnseen }) =>
      rowStatus(rowActivity(conversation, { finishedUnseen })),
    )
    expect(new Set(statuses)).toEqual(
      new Set([
        'working',
        'waiting',
        'input',
        'approval',
        'action',
        'failed',
        'done',
        null,
      ]),
    )
    const all = chats.map((chat) => chat.conversation)
    expect(new Set(all.map((chat) => chat.id)).size).toBe(chats.length)
    const projects = PREVIEW_PROJECTS.map((project) => project.id)
    for (const chat of all) expect(projects).toContain(chat.projectId)
    const harnesses = PREVIEW_HARNESSES.map((harness) => harness.id)
    for (const chat of all) expect(harnesses).toContain(chat.harness)
  })

  it('draws the same mix from the same seed, and another from another', () => {
    const mix = (seed: number) =>
      previewConversations({ now, random: seededPreviewRandom(seed) })
    expect(mix(7)).toEqual(mix(7))
    expect(mix(7)).not.toEqual(mix(8))
    expect(new Set(mix(7).map((chat) => chat.conversation.title)).size).toBe(8)
  })
})
