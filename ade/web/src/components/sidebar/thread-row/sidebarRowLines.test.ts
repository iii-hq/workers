import { describe, expect, it } from 'vitest'
import {
  DEFAULT_SIDEBAR_ROW_LAYOUT,
  resolveSidebarRowLayout,
} from '@/lib/sidebar-row-layout'
import { sidebarRowContent } from './sidebarRowContent'
import { draftCardHeight, resolveSidebarRowShape } from './sidebarRowLines'
import { base, sample } from './thread-row-samples'
import type { SidebarThreadRowProps } from './types'

describe('resolveSidebarRowShape', () => {
  const height = (
    props: Partial<SidebarThreadRowProps>,
    touch = false,
  ): number => {
    const all = { ...base, ...props }
    return resolveSidebarRowShape({
      variant: all.variant,
      layout: all.layout,
      content: sidebarRowContent(all),
      touch,
    }).height
  }
  const agents = { thread: sample({ runningSubagentCount: 2 }) }

  it('knows a row’s height from what it has to show', () => {
    expect(height({})).toBe(64)
    expect(height(agents)).toBe(82)
    expect(height({ variant: 'folder' })).toBe(36)
    expect(height({ variant: 'folder', ...agents })).toBe(36)
    expect(height({ variant: 'folder-multiline' })).toBe(36)
    expect(height({ variant: 'folder-multiline', ...agents })).toBe(54)
    expect(height({ variant: 'slim' }, true)).toBe(44)
  })

  it('gives a draft the height of a chat with nothing extra', () => {
    const at = (compact: boolean, touch = false) =>
      draftCardHeight(DEFAULT_SIDEBAR_ROW_LAYOUT, { compact, touch })
    expect(at(false)).toBe(height({}))
    expect(at(true)).toBe(36)
    expect(at(true, true)).toBe(44)
  })

  it('never makes a draft shorter than its own two lines', () => {
    const oneLine = resolveSidebarRowLayout({
      top: ['title', 'time'],
      middle: [],
      bottom: [],
      hidden: [],
    })
    expect(height({ layout: oneLine })).toBe(40)
    expect(draftCardHeight(oneLine, { compact: false, touch: false })).toBe(64)
  })

  it('gives every card the same height when the layout keeps its lines', () => {
    const layout = { ...DEFAULT_SIDEBAR_ROW_LAYOUT, keepLines: ['bottom'] }
    const kept = layout as typeof base.layout
    expect(height({ layout: kept })).toBe(82)
    expect(draftCardHeight(kept, { compact: false, touch: false })).toBe(82)
  })

  it('keeps no blank line for items the editor does not show', () => {
    const layout = resolveSidebarRowLayout({
      top: ['projectName', 'spacer', 'time'],
      middle: ['title', 'agents'],
      bottom: ['environment', 'terminals'],
      hidden: ['projectIcon', 'subagents'],
      keep: ['middle', 'bottom'],
    })
    expect(height({ layout })).toBe(64)
    expect(height({ layout, variant: 'folder-multiline' })).toBe(36)
    expect(draftCardHeight(layout, { compact: false, touch: false })).toBe(64)
  })
})
