import { describe, expect, it } from 'vitest'
import {
  DEFAULT_SIDEBAR_ROW_LAYOUT,
  resolveSidebarRowLayout,
} from '@/lib/sidebar-row-layout'
import { sidebarRowContent } from './sidebarRowContent'
import {
  cardLayout,
  draftCardHeight,
  resolveSidebarRowShape,
} from './sidebarRowLines'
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
  const badge = { pullRequestBadge: 'x' }

  it('knows a row’s height from what it has to show', () => {
    expect(height({})).toBe(64)
    expect(height(badge)).toBe(82)
    expect(height({ variant: 'folder' })).toBe(36)
    expect(height({ variant: 'folder', ...badge })).toBe(36)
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
      hidden: ['projectIcon', 'subagents', 'pullRequest', 'issues'],
      keep: ['middle', 'bottom'],
    })
    expect(height({ layout })).toBe(64)
    expect(draftCardHeight(layout, { compact: false, touch: false })).toBe(64)
  })
})

describe('a card that would have nothing beside its time', () => {
  const look = (
    props: Partial<SidebarThreadRowProps>,
    lines?: Record<string, string[]>,
  ) => {
    const all = { ...base, ...props }
    const content = sidebarRowContent(all)
    const layout = cardLayout(
      lines ? resolveSidebarRowLayout(lines) : all.layout,
      content,
    )
    const { height } = resolveSidebarRowShape({
      variant: 'card',
      layout,
      content,
    })
    const ids = (line: 'top' | 'middle' | 'bottom') =>
      layout[line].map(({ key }) => key.replace(/-\d$/, ''))
    return {
      height,
      top: ids('top'),
      rest: ids('middle').concat(ids('bottom')),
    }
  }
  const loose = { project: null }
  const nameless = { ...loose, providerEntryByInstanceId: new Map() }
  const besideName = ['projectIcon', 'projectName', 'spacer', 'time']
  const two = { thread: sample({ runningSubagentCount: 2 }) }

  it('has the harness there, mark and name, and nowhere else', () => {
    const card = look(loose)
    expect(card.height).toBe(64)
    expect(card.top.slice(0, 2)).toEqual(['agents', 'agents-name'])
    expect(card.top.at(-1)).toBe('time')
    expect(card.rest).not.toContain('agents')
    // As tall as one with a project, whatever else they have.
    expect(look({}).height).toBe(64)
    expect(look({ ...loose, ...two }).height).toBe(look(two).height)
  })

  it('is left as it is with a project', () => {
    expect(look({}).top).toEqual([
      'projectIcon',
      'projectName',
      'spacer',
      'time',
    ])
    expect(look({}).rest).toContain('agents')
  })

  it('has the model there where no harness is to be named', () => {
    expect(look(nameless)).toMatchObject({ height: 64 })
    expect(look(nameless).top).toEqual(['agents-model', ...besideName])
    expect(look({ ...nameless, ...two }).height).toBe(82)
    expect(look(loose, { hidden: ['agents'] }).top).toContain('agents-model')
    // A project nobody wants to see fills no line; the harness does.
    const hidden = ['projectIcon', 'projectName']
    expect(look({}, { hidden }).top).toContain('agents-name')
    expect(look({}, { hidden: [...hidden, 'agents'] }).top).toContain(
      'agents-model',
    )
  })

  it('names no project its header names', () => {
    expect(look({ underProject: true }).top).toContain('agents-name')
    const unnamed = { ...nameless, project: base.project, underProject: true }
    expect(look(unnamed)).toMatchObject({ height: 64 })
    expect(look(unnamed).top).toContain('agents-model')
  })

  it('shows what somebody else put on that line', () => {
    const lines = {
      top: ['subagents', 'spacer', 'time'],
      middle: ['title'],
      bottom: ['projectIcon', 'projectName', 'spacer', 'agents'],
    }
    expect(look({ ...loose, ...two }, lines).top).not.toContain('agents')
    expect(look(loose, lines).top).toContain('agents-name')
    const linked = { ...loose, pullRequestBadge: 'x' }
    const badge = { ...lines, top: ['pullRequest', 'time'] }
    expect(look(linked, badge).top).not.toContain('agents')
    expect(look(linked).top).toContain('agents-name')
    const own = { ...lines, top: ['agents', 'time'], bottom: [] }
    expect(look(loose, own).top.slice(0, 2)).toEqual(['agents', 'time'])
    expect(look(nameless, { ...lines, top: ['title', 'time'] }).top).toEqual([
      'title',
      'time',
    ])
  })

  it('has a name beside the time wherever the time stands', () => {
    const rest = { middle: ['title'], bottom: ['spacer', 'agents'] }
    for (const top of [
      ['time', 'projectName'],
      ['spacer', 'time', 'spacer'],
    ]) {
      expect(look(loose, { ...rest, top }).top).toContain('agents-name')
      expect(look(nameless, { ...rest, top }).top).toContain('agents-model')
    }
  })

  it('changes no height where every card is equally tall', () => {
    const kept = (stored: Record<string, string[]>) =>
      resolveSidebarRowLayout({ ...stored, keep: ['middle', 'bottom'] })
    const usual = {
      top: ['projectIcon', 'projectName', 'spacer', 'time'],
      middle: ['title'],
      bottom: ['agents'],
    }
    for (const layout of [
      kept(usual),
      // Nothing but the harness on the bottom line.
      kept({ ...usual, hidden: ['subagents'] }),
      kept({ ...usual, middle: ['title', 'agents'], bottom: ['subagents'] }),
    ]) {
      const card = look({ ...loose, layout })
      expect(card.top).toContain('agents-name')
      expect(card.height).toBe(look({ layout }).height)
      expect(look({ ...nameless, layout }).height).toBe(82)
    }
  })
})
