// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it } from 'vitest'
import {
  DEFAULT_APPEARANCE,
  readAppearance,
  writeAppearance,
} from '@/lib/appearance-prefs'
import { bootEngineId } from '@/lib/engine-storage'
import {
  DEFAULT_SIDEBAR_ROW_LAYOUT,
  moveSidebarRowToken,
} from '@/lib/sidebar-row-layout'
import {
  readSidebarRowLayout,
  takeAgentRows,
  undoAgentRows,
} from '@/lib/sidebar-row-layout-store'
import { takeOver } from '@/lib/theme/library'
import { AgentLookInBar, AgentLookNotice } from './AgentLookNotice'
;(
  globalThis as { IS_REACT_ACT_ENVIRONMENT?: boolean }
).IS_REACT_ACT_ENVIRONMENT = true

let root: Root
let host: HTMLElement
const forest = {
  id: 'agent-1',
  name: 'Forest',
  dark: { colors: { background: 'oklch(0.2 0 0)' } },
  by_agent: true as const,
  offered: true as const,
}

beforeEach(() => {
  host = document.createElement('div')
  document.body.append(host)
  root = createRoot(host)
  act(() => root.render(<AgentLookNotice />))
})
afterEach(() => {
  act(() => {
    root.unmount()
    writeAppearance(DEFAULT_APPEARANCE)
    undoAgentRows()
  })
  host.remove()
  localStorage.clear()
})

const press = (label: string) =>
  act(async () =>
    [...host.querySelectorAll('button')]
      .find((button) => button.textContent === label)
      ?.click(),
  )

it('says who changed the look, until it is undone', async () => {
  expect(host.textContent).toBe('')
  act(
    () =>
      void writeAppearance({
        darkTheme: 'ocean',
        agentLook: { id: 'agent-1', theme: forest },
      }),
  )
  expect(host.textContent).toContain('Look by an agent: Forest')
  await press('Undo')
  expect(host.textContent).toBe('')
  expect(readAppearance().darkTheme).toBe('ocean')
})

it('says so when it could not be kept, and leaves the choice open', async () => {
  // The themes are the server's, and it hasn't answered yet.
  takeOver([forest])
  act(
    () =>
      void writeAppearance({
        agentLook: { id: 'agent-1', theme: forest, engine: bootEngineId() },
      }),
  )
  await press('Keep')
  expect(host.querySelector('[role="alert"]')?.textContent).toContain(
    'It wasn’t kept.',
  )
  await press('Undo')
  expect(readAppearance().agentLook).toBeNull()
})

it("names one of iii's own", () => {
  act(() => void writeAppearance({ agentLook: { id: 'iris' } }))
  expect(host.textContent).toContain('Iris')
  act(() => void writeAppearance({ agentLook: { id: 'iii' } }))
  expect(host.textContent).toContain(': iii')
})

describe('with the chat rows', () => {
  const look = (id: string, change: string) =>
    act(() => void writeAppearance({ agentLook: { id }, agentChange: change }))
  const rows = (change: string, item = 'issues') =>
    act(() =>
      takeAgentRows(
        change,
        moveSidebarRowToken(readSidebarRowLayout(), item, 'hidden', 0),
      ),
    )
  const lines = () =>
    [...host.querySelectorAll('section')].map((line) =>
      line.getAttribute('aria-label'),
    )
  const LOOK = 'Look changed by an agent'
  const ROWS = 'Chat rows arranged by an agent'
  const button = (line: string, label: string) => {
    const found = [
      ...host.querySelectorAll(`section[aria-label="${line}"] button`),
    ].find((one) => one.textContent === label)
    if (!(found instanceof HTMLElement)) throw new Error(`${line}: no ${label}`)
    return found
  }
  const nextFrame = () =>
    act(() => new Promise<void>((done) => requestAnimationFrame(() => done())))
  /** As with the keyboard or the mouse: the button has the focus. */
  const answer = async (line: string, label: string) => {
    const pressed = button(line, label)
    pressed.focus()
    await act(async () => pressed.click())
    await nextFrame()
  }

  it('names both, and each answer is only for its own', async () => {
    look('iris', 'look-1')
    rows('rows-1')
    expect(lines()).toEqual([LOOK, ROWS])
    const said = [...host.querySelectorAll('[role="status"]')]
    expect(said.map(({ textContent }) => textContent)).toEqual([
      `${LOOK}: Iris`,
      ROWS,
    ])
    await answer(ROWS, 'Undo')
    expect(lines()).toEqual([LOOK])
    expect(readSidebarRowLayout()).toEqual(DEFAULT_SIDEBAR_ROW_LAYOUT)
    expect(readAppearance().agentLook?.id).toBe('iris')
    // The button is gone with its line; the focus goes to the one left.
    expect(document.activeElement).toBe(button(LOOK, 'Undo'))

    rows('rows-2')
    await answer(LOOK, 'Keep')
    expect(lines()).toEqual([ROWS])
    expect(readAppearance()).toMatchObject({ darkTheme: 'iris' })
    await answer(ROWS, 'Keep')
    expect(host.textContent).toBe('')
    expect(readSidebarRowLayout().hidden).toHaveLength(1)
  })

  it('has one change in the menu bar, and two in the note at every width', async () => {
    act(() =>
      root.render(
        <>
          <div data-testid="bar">
            <AgentLookInBar />
          </div>
          <AgentLookNotice hasBar />
        </>,
      ),
    )
    const bar = () =>
      [...host.querySelectorAll('[data-testid="bar"] section')].map((line) =>
        line.getAttribute('aria-label'),
      )
    /** The note's lines, unless the bar has them at this width. */
    const noted = () =>
      [
        ...host.querySelectorAll('.fixed:not([class*="xl:hidden"]) section'),
      ].map((line) => line.getAttribute('aria-label'))
    expect(lines()).toEqual([])
    rows('rows-1')
    expect([bar(), noted()]).toEqual([[ROWS], []])
    button(ROWS, 'Keep').focus()
    look('iris', 'look-1')
    expect([bar(), noted()]).toEqual([[], [LOOK, ROWS]])
    // Whoever was about to answer in the bar goes on in the note.
    await nextFrame()
    expect(document.activeElement).toBe(button(LOOK, 'Undo'))
    await answer(LOOK, 'Undo')
    expect([bar(), noted()]).toEqual([[ROWS], []])
    // The line left has moved into the bar, and the focus is there.
    expect(document.activeElement).toBe(button(ROWS, 'Undo'))
    await answer(ROWS, 'Keep')
    expect(lines()).toEqual([])
  })

  it('has nothing to say where the rows are the person’s own again', () => {
    act(() => takeAgentRows('rows-1', DEFAULT_SIDEBAR_ROW_LAYOUT))
    expect(host.textContent).toBe('')
    rows('rows-2')
    expect(lines()).toEqual([ROWS])
    act(() => takeAgentRows('rows-3', DEFAULT_SIDEBAR_ROW_LAYOUT))
    expect(host.textContent).toBe('')
  })

  it('leaves the focus where the person put it meanwhile', async () => {
    look('iris', 'look-1')
    rows('rows-1')
    const composer = document.createElement('input')
    document.body.append(composer)
    await act(async () => {
      button(ROWS, 'Undo').click()
      composer.focus()
    })
    await nextFrame()
    expect(document.activeElement).toBe(composer)
    composer.remove()
  })

  it('says a second change again', () => {
    rows('rows-1')
    const said = () => host.querySelectorAll('[role="status"]')[1].firstChild
    const before = said()
    rows('rows-2', 'agents')
    expect(said()).not.toBe(before)
  })
})
