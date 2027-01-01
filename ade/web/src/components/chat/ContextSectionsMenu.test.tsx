// @vitest-environment jsdom
import { act, useState } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { setChatCapabilitiesForTests } from '@/lib/chat-capabilities'
import {
  moveSection,
  resetFoldedGroups,
  setSectionHidden,
} from '@/lib/context-groups'
import { ContextSectionsMenu } from './ContextSectionsMenu'

let root: Root | null = null

function Menu() {
  const [open, setOpen] = useState(false)
  return (
    <ContextSectionsMenu
      phone={false}
      open={open}
      empty={new Set(['images', 'project:branch'])}
      onOpenChange={setOpen}
    />
  )
}

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  window.localStorage.clear()
  resetFoldedGroups()
  root = createRoot(document.body.appendChild(document.createElement('div')))
  act(() =>
    root?.render(
      <TooltipProvider delay={0}>
        <Menu />
      </TooltipProvider>,
    ),
  )
})

afterEach(() => {
  act(() => root?.unmount())
  root = null
  setChatCapabilitiesForTests(null)
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const button = (label: string) =>
  [...document.querySelectorAll('button')].find(
    (el) =>
      el.getAttribute('aria-label') === label ||
      el.textContent?.trim() === label,
  )
const open = () => {
  const trigger = button('Sections') as HTMLButtonElement
  act(() => {
    trigger.dispatchEvent(
      new PointerEvent('pointerdown', { bubbles: true, button: 0 }),
    )
    trigger.click()
  })
}
const names = () =>
  [...document.querySelectorAll('li[data-reorder-item]')].map((li) =>
    li.getAttribute('data-reorder-item'),
  )
const stored = (key: string): string[] =>
  JSON.parse(window.localStorage.getItem(key) ?? '[]')

describe('the Sections menu', () => {
  it('lists every section in panel order, ticked when shown', () => {
    open()
    // Finished checklists, the common sections, then the ADE's own (D11).
    expect(names()).toEqual([
      'checklists',
      'subagents',
      'prs',
      'links',
      'attachments',
      'images',
      'tracking',
      'project',
      'changes',
      'tickets',
      'observers',
      'context',
    ])
    const links = document.querySelector(
      'li[data-reorder-item="links"] input[type="checkbox"]',
    ) as HTMLInputElement
    expect(links.checked).toBe(true)
    act(() => links.click())
    expect(stored('iii-context-hidden')).toEqual(['links'])
    expect(links.checked).toBe(false)
  })

  it('puts Servers beside Project, also into an order kept before', () => {
    act(() => setChatCapabilitiesForTests({ servers: true }))
    open()
    expect(names().slice(7, 10)).toEqual(['project', 'servers', 'changes'])
    act(() => moveSection(['project', 'links'], 'links', { before: 'project' }))
    const kept = names()
    expect(kept.indexOf('servers')).toBe(kept.indexOf('project') + 1)
  })

  it('has Limits and Context window, off until somebody ticks them', () => {
    act(() => setChatCapabilitiesForTests({ accountUsage: true }))
    // An older choice says nothing about them, and stays as it was.
    act(() => setSectionHidden('links', true))
    open()
    const box = (id: string) =>
      document.querySelector(
        `li[data-reorder-item="${id}"] input[type="checkbox"]`,
      ) as HTMLInputElement
    expect(names().slice(-3)).toEqual(['observers', 'limits', 'context'])
    expect(box('limits').checked).toBe(false)
    expect(box('context').checked).toBe(false)
    act(() => box('limits').click())
    expect(box('limits').checked).toBe(true)
    expect(stored('iii-context-hidden')).toEqual(['links'])
    act(() => (button('Reset to default') as HTMLButtonElement).click())
    expect(box('limits').checked).toBe(false)
    expect(box('links').checked).toBe(true)
  })

  it('has a tick for each row of Project, which goes with its section', () => {
    open()
    const box = (label: string) =>
      [...document.querySelectorAll('label')]
        .find((el) => el.textContent?.startsWith(label))
        ?.querySelector('input') as HTMLInputElement
    act(() => box('Branch').click())
    expect(stored('iii-context-hidden')).toEqual(['project:branch'])
    expect(box('Folder').disabled).toBe(false)
    act(() => box('Project').click())
    expect(box('Folder').disabled).toBe(true)
    // What was chosen for the rows is still there.
    expect(box('Folder').checked).toBe(true)
    expect(box('Branch').checked).toBe(false)
  })

  it('says which items have nothing to show', () => {
    open()
    const said = [...document.querySelectorAll('label')]
      .map((el) => el.textContent ?? '')
      .filter((text) => text.endsWith('empty'))
    expect(said).toEqual(['Imagesempty', 'Branchempty'])
  })

  it('moves a section with its handle; the reset brings back the order and what was hidden', () => {
    open()
    const reset = () => button('Reset to default') as HTMLButtonElement
    expect(reset().disabled).toBe(true)
    act(() => setSectionHidden('images', true))
    expect(reset().disabled).toBe(false)
    const handle = button('Move Links') as HTMLButtonElement
    act(() => {
      handle.dispatchEvent(
        new KeyboardEvent('keydown', { key: 'Home', bubbles: true }),
      )
    })
    expect(names()[0]).toBe('links')
    expect(stored('iii-context-order')[0]).toBe('links')
    act(() => reset().click())
    expect(names()[0]).toBe('checklists')
    expect(stored('iii-context-order')).toEqual([])
    expect(stored('iii-context-hidden')).toEqual([])
  })
})
