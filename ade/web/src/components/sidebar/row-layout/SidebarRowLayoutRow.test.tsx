// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from 'vitest'
import {
  DEFAULT_SIDEBAR_ROW_LAYOUT,
  moveSidebarRowToken,
  resolveSidebarRowLayout,
  type SidebarRowLine,
} from '@/lib/sidebar-row-layout'
import {
  readSidebarRowLayout,
  resetSidebarRowLayout,
  SIDEBAR_ROW_LAYOUT_KEY,
  saveSidebarRowLayout,
  takeAgentRows,
} from '@/lib/sidebar-row-layout-store'
import { SidebarRowLayoutRow } from './SidebarRowLayoutRow'

let host: HTMLDivElement
let root: Root

/* Lanes 40px apart, their chips 100px wide side by side: jsdom lays nothing out. */
const LANE = 40
const CHIP = 100
let scrolled = 0
/* How far down the lanes are in sight. */
let inSight = 1000
function fakeRect(this: HTMLElement): DOMRect {
  const rect = (left: number, top: number, width: number, height: number) =>
    ({
      left,
      top,
      width,
      height,
      x: left,
      y: top,
      right: left + width,
      bottom: top + height,
    }) as DOMRect
  const lane = this.closest<HTMLElement>('[data-layout-line]')
  if (this.matches('[data-layout-scroll]')) return rect(0, 0, 1000, inSight)
  if (!lane) return rect(0, 0, 0, 0)
  const lanes = [...document.querySelectorAll('[data-layout-line]')]
  const top = lanes.indexOf(lane) * (LANE + 10) - scrolled
  if (this === lane) return rect(0, top, 1000, LANE)
  const chips = [...lane.querySelectorAll('[data-layout-key]')]
  return rect(chips.indexOf(this) * CHIP, top + 5, CHIP, 30)
}

// Loaded once: on a busy machine it takes longer than one test may.
beforeAll(async () => void (await import('./SidebarRowLayoutEditor')), 60_000)

beforeEach(() => {
  scrolled = 0
  inSight = 1000
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.spyOn(HTMLElement.prototype, 'getBoundingClientRect').mockImplementation(
    fakeRect,
  )
  act(() => resetSidebarRowLayout())
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  act(() => root.render(<SidebarRowLayoutRow />))
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.restoreAllMocks()
  vi.unstubAllGlobals()
})

const button = (name: string, within: ParentNode = document) =>
  [...within.querySelectorAll('button')].find(
    (b) => b.getAttribute('aria-label') === name || b.textContent === name,
  )

async function openEditor() {
  await act(async () => button('Customize')?.click())
  // The editor is a download of its own.
  await act(async () => void (await import('./SidebarRowLayoutEditor')))
  const dialog = document.querySelector<HTMLElement>('[role="dialog"]')
  if (!dialog) throw new Error('the editor did not open')
  return dialog
}

const shown = (line: SidebarRowLine) =>
  [
    ...document.querySelectorAll<HTMLElement>(
      `[data-layout-line="${line}"] [data-layout-key]`,
    ),
  ].map((chip) => chip.dataset.layoutKey)

const chip = (key: string) => {
  const found = document.querySelector<HTMLElement>(
    `[data-layout-key="${key}"]`,
  )
  if (!found) throw new Error(`no chip ${key}`)
  return found
}

const press = (key: string, on: Element) =>
  act(async () => {
    on.dispatchEvent(
      new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true }),
    )
  })

const saved = (line: SidebarRowLine) =>
  readSidebarRowLayout()[line].map((token) => token.id)

const said = () => document.body.textContent ?? ''

const pointer = (type: string, x: number, y: number) =>
  new PointerEvent(type, {
    bubbles: true,
    cancelable: true,
    pointerId: 1,
    pointerType: 'mouse',
    isPrimary: true,
    button: type === 'pointermove' ? -1 : 0,
    buttons: type === 'pointerup' ? 0 : 1,
    clientX: x,
    clientY: y,
  })

/** Where a point in a lane is, `chips` chips in. */
const spot = (line: SidebarRowLine, chips: number): [number, number] => [
  chips * CHIP + 1,
  ['top', 'middle', 'bottom', 'hidden'].indexOf(line) * (LANE + 10) + 20,
]

async function pickUp(key: string, to: [number, number]) {
  const rect = chip(key).getBoundingClientRect()
  const from: [number, number] = [rect.left + 10, rect.top + 10]
  await act(async () => {
    chip(key).dispatchEvent(pointer('pointerdown', ...from))
  })
  await act(async () => {
    document.body.dispatchEvent(pointer('pointermove', from[0] + 6, from[1]))
  })
  await act(async () => {
    document.body.dispatchEvent(pointer('pointermove', ...to))
  })
}
/** A release, and the click the browser sends after it. */
const letGo = (at: [number, number]) =>
  act(async () => {
    document.body.dispatchEvent(pointer('pointerup', ...at))
    document.body.click()
  })

describe('the settings row', () => {
  it('offers a reset only for a layout of one’s own', () => {
    expect(button('Reset chat rows to default')).toBeUndefined()
    act(() =>
      saveSidebarRowLayout({
        ...DEFAULT_SIDEBAR_ROW_LAYOUT,
        keepLines: ['middle', 'bottom'],
      }),
    )
    act(() => button('Reset chat rows to default')?.click())
    expect(localStorage.getItem(SIDEBAR_ROW_LAYOUT_KEY)).toBeNull()
    expect(button('Reset chat rows to default')).toBeUndefined()
    // It is gone, and whoever pressed it with a key goes on from beside it.
    expect(document.activeElement).toBe(button('Customize'))
  })

  it('offers it over an agent’s, also where that looks like iii’s own', () => {
    act(() => {
      saveSidebarRowLayout(
        moveSidebarRowToken(DEFAULT_SIDEBAR_ROW_LAYOUT, 'agents', 'hidden', 0),
      )
      takeAgentRows('one', DEFAULT_SIDEBAR_ROW_LAYOUT)
    })
    act(() => button('Reset chat rows to default')?.click())
    expect(localStorage.getItem(SIDEBAR_ROW_LAYOUT_KEY)).toBeNull()
    expect(said()).not.toContain('arranged by an agent')
    expect(button('Reset chat rows to default')).toBeUndefined()
  })

  it.each([
    ['Undo', undefined],
    ['Keep', 'issues'],
  ])('answers an agent’s arrangement here, too: %s', async (label, item) => {
    act(() =>
      takeAgentRows(
        label,
        moveSidebarRowToken(DEFAULT_SIDEBAR_ROW_LAYOUT, 'issues', 'hidden', 0),
      ),
    )
    expect(said()).toContain('Chat rows arranged by an agent')
    act(() => button(label)?.click())
    expect(said()).not.toContain('arranged by an agent')
    expect(readSidebarRowLayout().hidden[0]?.id).toBe(item)
    expect(document.activeElement).toBe(button('Customize'))
  })
})

describe('the editor', () => {
  describe('while an agent’s arrangement is on', () => {
    const LINE = 'Chat rows arranged by an agent'
    beforeEach(() =>
      act(() => {
        const own = moveSidebarRowToken(
          DEFAULT_SIDEBAR_ROW_LAYOUT,
          'agents',
          'hidden',
          0,
        )
        saveSidebarRowLayout(own)
        takeAgentRows('one', moveSidebarRowToken(own, 'issues', 'hidden', 0))
      }),
    )

    it('changes that one, and its Undo goes back before both', async () => {
      const dialog = await openEditor()
      expect(shown('hidden')).toEqual(['issues', 'agents'])
      await press('ArrowDown', chip('title'))
      expect(shown('bottom')).toContain('title')
      expect(dialog.textContent).toContain(LINE)
      act(() => button('Undo', dialog)?.click())
      expect(shown('hidden')).toEqual(['agents'])
      expect(shown('middle')).toEqual(['title'])
      expect(dialog.textContent).not.toContain(LINE)
      expect(document.activeElement).toBe(button('Done', dialog))
    })

    it('resets to iii’s own, the person’s included', async () => {
      const dialog = await openEditor()
      act(() => button('Reset', dialog)?.click())
      expect(shown('hidden')).toEqual([])
      expect(dialog.textContent).not.toContain(LINE)
      expect(localStorage.getItem(SIDEBAR_ROW_LAYOUT_KEY)).toBeNull()
    })
  })

  it('shows every line, without the items iii has no data for', async () => {
    await openEditor()
    expect(shown('top')).toEqual([
      'projectIcon',
      'projectName',
      'spacer-0',
      'time',
    ])
    expect(shown('bottom')).toEqual([
      'spacer-1',
      'subagents',
      'pullRequest',
      'issues',
      'agents',
    ])
    expect(shown('hidden')).toEqual([])
    // The layout still names them, for when the list knows them.
    expect(saved('bottom')).toEqual(
      expect.arrayContaining(['environment', 'terminals']),
    )
  })

  it('moves an item with the arrow keys, says so and keeps the focus on it', async () => {
    await openEditor()
    chip('time').focus()
    await press('ArrowDown', chip('time'))
    expect(shown('middle')).toEqual(['title', 'time'])
    expect(said()).toContain('Time moved to Middle, position 2 of 2.')
    expect(document.activeElement).toBe(chip('time'))
    await press('ArrowLeft', chip('time'))
    expect(shown('middle')).toEqual(['time', 'title'])
    // Those the editor does not show are still where they were.
    await press('ArrowDown', chip('time'))
    expect(shown('bottom')[0]).toBe('time')
    expect(saved('bottom')).toContain('environment')
    expect(saved('bottom')).toContain('terminals')
  })

  it('never hides the title', async () => {
    await openEditor()
    await press('ArrowDown', chip('title'))
    expect(saved('bottom')).toContain('title')
    await press('ArrowDown', chip('title'))
    expect(saved('hidden')).not.toContain('title')
  })

  it('stays open for the next click after a drag', async () => {
    const dialog = await openEditor()
    await pickUp('time', spot('middle', 1))
    // Let go over another element, the browser clicks what holds both.
    await act(async () => {
      dialog.dispatchEvent(pointer('pointerup', ...spot('middle', 1)))
      dialog.click()
    })
    expect(shown('middle')).toContain('time')
    const spacer = button('Spacer', dialog)
    await act(async () => {
      spacer?.dispatchEvent(pointer('pointerdown', 0, 0))
      spacer?.dispatchEvent(pointer('pointerup', 0, 0))
      spacer?.click()
    })
    expect(said()).toContain('Added Spacer')
    expect(button('Customize')?.getAttribute('aria-expanded')).toBe('true')
  })

  it('adds a spacer, and removes one that is hidden', async () => {
    const dialog = await openEditor()
    act(() => button('Spacer', dialog)?.click())
    expect(shown('bottom')).toHaveLength(6)
    expect(shown('bottom').at(-1)).toBe('spacer-2')
    expect(said()).toContain('Added Spacer to Bottom, position 6 of 6.')
    await press('ArrowDown', chip('spacer-2'))
    expect(said()).toContain('Removed Spacer.')
    expect(shown('bottom')).toHaveLength(5)
    expect(localStorage.getItem(SIDEBAR_ROW_LAYOUT_KEY)).toBeNull()
  })

  it('drops nothing into a lane the footer covers', async () => {
    await openEditor()
    const hidden = spot('hidden', 0)
    inSight = hidden[1] - 5
    await pickUp('time', hidden)
    expect(document.querySelector('[data-insertion-mark]')).toBeNull()
    await letGo(hidden)
    expect(shown('hidden')).toEqual([])
    inSight = 1000
    await pickUp('time', hidden)
    await letGo(hidden)
    expect(shown('hidden')).toEqual(['time'])
  })

  it('announces every spacer that is removed, however it goes', async () => {
    const dialog = await openEditor()
    act(() => button('Spacer', dialog)?.click())
    act(() => button('Spacer', dialog)?.click())
    const live = dialog.querySelector('[aria-live]') as HTMLElement
    await press('ArrowDown', chip('spacer-3'))
    const first = live.firstElementChild
    await press('ArrowDown', chip('spacer-2'))
    // The same words again: a screen reader only reads what was added.
    expect(live.textContent).toBe('Removed Spacer.')
    expect(live.firstElementChild).not.toBe(first)
    await pickUp('spacer-1', spot('hidden', 0))
    await letGo(spot('hidden', 0))
    expect(said()).toContain('Removed Spacer.')
    expect(said()).not.toContain('Dropped Spacer.')
  })

  it('drops an item where the mark is after scrolling with it in hand', async () => {
    await openEditor()
    await pickUp('projectName', spot('middle', 1))
    // The lanes go up by one: Bottom is where Middle was.
    scrolled = LANE + 10
    await letGo(spot('middle', 1))
    expect(shown('bottom')).toEqual([
      'spacer-1',
      'projectName',
      'subagents',
      'pullRequest',
      'issues',
      'agents',
    ])
  })

  it('keeps Done and the close button out of what scrolls', async () => {
    const dialog = await openEditor()
    const middle = dialog.querySelector('[data-layout-scroll]') as HTMLElement
    expect(middle.className).toContain('overflow-y-auto')
    expect(dialog.className).not.toContain('overflow-y-auto')
    expect(middle.querySelector('[data-layout-line]')).not.toBeNull()
    for (const name of ['Done', 'Close'])
      expect(middle.contains(button(name, dialog) ?? middle), name).toBe(false)
  })

  it('drops an item where the mark is', async () => {
    await openEditor()
    await pickUp('projectName', spot('bottom', 2))
    const mark = document.querySelector('[data-insertion-mark]')
    expect(
      mark?.closest('[data-layout-line]')?.getAttribute('data-layout-line'),
    ).toBe('bottom')
    // Nothing moves before the release.
    expect(shown('top')).toContain('projectName')
    await letGo(spot('bottom', 2))
    expect(shown('bottom')).toEqual([
      'spacer-1',
      'subagents',
      'projectName',
      'pullRequest',
      'issues',
      'agents',
    ])
    expect(document.querySelector('[data-insertion-mark]')).toBeNull()
    expect(said()).toContain('Dropped Project name.')
    // The click that ends a drag is not one beside the dialog.
    expect(document.querySelector('[role="dialog"]')).not.toBeNull()
  })

  it('puts the item back on Escape and outside the lanes, and stays open', async () => {
    await openEditor()
    await pickUp('time', spot('hidden', 0))
    await press('Escape', document.body)
    await letGo(spot('hidden', 0))
    expect(shown('top')).toContain('time')
    expect(document.querySelector('[role="dialog"]')).not.toBeNull()
    await pickUp('time', [5, 900])
    await letGo([5, 900])
    expect(shown('top')).toContain('time')
    expect(said()).toContain('Put Time back.')
  })

  it('keeps every line for rows of the same height', async () => {
    const dialog = await openEditor()
    const radios = [...dialog.querySelectorAll<HTMLElement>('[role="radio"]')]
    await act(async () => radios[1].click())
    expect(readSidebarRowLayout().keepLines).toEqual(['middle', 'bottom'])
    await act(async () => button('Reset', dialog)?.click())
    expect(readSidebarRowLayout().keepLines).toEqual([])
    expect(document.activeElement).toBe(button('Done', dialog))
  })
})

describe('the preview', () => {
  const samples = (dialog: Element) => [
    ...dialog.querySelectorAll<HTMLElement>(
      '[data-row-preview] [data-row-variant]',
    ),
  ]

  it('draws the sidebar’s own rows, laid out as the layout is stored', async () => {
    const dialog = await openEditor()
    expect(samples(dialog)).toHaveLength(8)
    expect(samples(dialog)[0].textContent).toMatch(/^ASacme-shopWorking/)
    await press('ArrowDown', chip('projectName'))
    expect(samples(dialog)[0].textContent).toMatch(/^ASWorking/)
  })

  it('leaves no line blank, as the list does', async () => {
    const dialog = await openEditor()
    const hide = (...hidden: string[]) =>
      act(() => saveSidebarRowLayout(resolveSidebarRowLayout({ hidden })))
    const forms = () =>
      new Set(samples(dialog).map((sample) => sample.dataset.rowVariant))
    const names = () => dialog.querySelectorAll('[data-harness-name]').length
    expect(names()).toBe(0)
    hide('projectIcon', 'projectName')
    expect(names()).toBe(samples(dialog).length)
    expect(forms()).toEqual(new Set(['card']))
    hide('projectIcon', 'projectName', 'agents')
    expect(names()).toBe(0)
    // Then the model's name stands over the title.
    expect(dialog.querySelectorAll('[data-model-name]')).toHaveLength(
      samples(dialog).length,
    )
    expect(forms()).toEqual(new Set(['card']))
  })

  it('has a sample for a pin, an unread finish and sub-agents at work', async () => {
    const dialog = await openEditor()
    expect(
      samples(dialog)[0].querySelector('[aria-label="Pinned"]'),
    ).toBeTruthy()
    expect(samples(dialog)[2].textContent).toContain('Done')
    expect(
      samples(dialog)[4].querySelector('[aria-label="2 sub-agents running"]'),
    ).toBeTruthy()
  })

  it('draws made-up badges, which follow the layout like the rest', async () => {
    const dialog = await openEditor()
    const names = () =>
      [...samples(dialog)[0].querySelectorAll('[data-linked-badge]')].map(
        (badge) => [badge.textContent, badge.getAttribute('aria-label')],
      )
    expect(names()).toEqual([
      ['18642', 'PR #18642, open: Add dynamic workflows to mobile'],
      ['+2', '2 linked issues'],
    ])
    await press('ArrowDown', chip('pullRequest'))
    expect(shown('hidden')).toEqual(['pullRequest'])
    expect(names().map(([text]) => text)).toEqual(['+2'])
  })

  it('gives every wrapped preview title the same weight', async () => {
    const dialog = await openEditor()
    act(() =>
      saveSidebarRowLayout(resolveSidebarRowLayout({ middle: ['title:wrap'] })),
    )
    for (const sample of samples(dialog)) {
      const title = sample.querySelector('[data-row-title]')
      expect(title?.classList.contains('line-clamp-2')).toBe(true)
      expect(title?.classList.contains('font-normal')).toBe(true)
      expect(title?.classList.contains('font-medium')).toBe(false)
    }
  })

  it('lets nothing on a sample act', async () => {
    const dialog = await openEditor()
    const sample = samples(dialog)[0]
    const click = new MouseEvent('click', { bubbles: true, cancelable: true })
    act(() => void sample.dispatchEvent(click))
    expect(click.defaultPrevented).toBe(true)
    // Nor is it offered as something that would.
    const list = dialog.querySelector('[data-row-preview]') as HTMLElement
    expect(list.querySelectorAll('button, a, [role="button"]')).toHaveLength(0)
    expect(list.querySelectorAll('[tabindex]')).toHaveLength(0)
  })

  it('draws another mix, and its width follows the keys and resets', async () => {
    const dialog = await openEditor()
    const first = dialog.querySelector('[data-row-preview]')?.textContent
    act(() => button('Randomize', dialog)?.click())
    expect(dialog.querySelector('[data-row-preview]')?.textContent).not.toBe(
      first,
    )

    const handle = dialog.querySelector<HTMLElement>('[role="separator"]')
    const box = handle?.parentElement?.parentElement
    if (!handle || !box) throw new Error('no width handle')
    Object.defineProperty(box, 'clientWidth', { value: 270 })
    const width = () => handle.getAttribute('aria-valuenow')
    const max = () => Number(handle.getAttribute('aria-valuemax'))
    expect(width()).toBe('220')
    expect(max()).toBeGreaterThanOrEqual(220)
    await press('ArrowRight', handle)
    expect(width()).toBe('236')
    // No wider than the box around it.
    await press('ArrowRight', handle)
    expect(width()).toBe('238')
    expect(max()).toBe(238)
    act(() => {
      handle.dispatchEvent(new MouseEvent('dblclick', { bubbles: true }))
    })
    expect(width()).toBe('220')
  })
})
