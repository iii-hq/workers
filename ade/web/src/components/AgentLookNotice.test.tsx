// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it } from 'vitest'
import {
  DEFAULT_APPEARANCE,
  readAppearance,
  writeAppearance,
} from '@/lib/appearance-prefs'
import { bootEngineId } from '@/lib/engine-storage'
import { chooseThemes, chosenTheme } from '@/lib/theme/colors'
import { takeOver } from '@/lib/theme/library'
import { AgentLookNotice } from './AgentLookNotice'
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
    chooseThemes({ light: 'iii', dark: 'iii' })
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
  act(() => {
    chooseThemes({ dark: 'ocean' })
    writeAppearance({ agentLook: { id: 'agent-1', theme: forest } })
  })
  expect(host.textContent).toContain('Look by an agent: Forest')
  await press('Undo')
  expect(host.textContent).toBe('')
  expect(chosenTheme('dark')).toBe('ocean')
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
