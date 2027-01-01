// @vitest-environment jsdom
import { act } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { partCommands } from '@/lib/parts/part-commands'
import { createPartKind, type PartOffer } from '@/lib/parts/part-kind'
import { ForcePart, PartLook, type ReadyPart } from './PartLook'
import { PartQuestion } from './PartQuestion'
import { PartRow } from './PartRow'

let host: HTMLElement
let root: Root
beforeEach(() => {
  ;(globalThis as Record<string, unknown>).IS_REACT_ACT_ENVIRONMENT = true
  localStorage.clear()
  host = document.body.appendChild(document.createElement('div'))
  root = createRoot(host)
})
afterEach(() => {
  act(() => root.unmount())
  host.remove()
  vi.restoreAllMocks()
})

const look = (
  key: string,
  Component: ReadyPart<{ words: string }>['Component'],
): ReadyPart<{ words: string }> => ({ key, title: key, Component })
const looks = () => {
  const kind = createPartKind<ReadyPart<{ words: string }>>({
    entry: 'console-test',
    standard: 'ade:new',
    standIn: 'ade:old',
  })
  for (const one of [
    look('ade:new', ({ words }) => <p>New {words}</p>),
    look('ade:old', ({ words }) => <p>Old {words}</p>),
    look('ade:broken', () => {
      throw new Error('broken')
    }),
  ])
    kind.offer(one)
  return kind
}

it('draws the chosen look in every place at once', () => {
  const kind = looks()
  act(() =>
    root.render(
      <>
        <PartLook kind={kind} props={{ words: 'here' }} />
        <PartLook kind={kind} props={{ words: 'there' }} />
        <ForcePart kind={kind} look="ade:new">
          <PartLook kind={kind} props={{ words: 'forced' }} />
        </ForcePart>
      </>,
    ),
  )
  expect(host.textContent).toBe('New hereNew thereNew forced')
  act(() => kind.choose('ade:old'))
  expect(host.textContent).toBe('Old hereOld thereNew forced')
})

it('gives a look that throws its stand-in, and the next choice a new try', () => {
  vi.spyOn(console, 'error').mockImplementation(() => undefined)
  const kind = looks()
  act(() => kind.choose('ade:broken'))
  act(() => root.render(<PartLook kind={kind} props={{ words: 'here' }} />))
  expect(host.textContent).toBe('Old here')
  act(() => kind.choose('ade:new'))
  expect(host.textContent).toBe('New here')
})

it('offers every look in Settings while the chosen one is not drawn', () => {
  const kind = createPartKind<PartOffer>({
    entry: 'console-test',
    standard: 'ade:own',
  })
  kind.offer({ key: 'ade:own', title: 'Own' })
  const row = <PartRow kind={kind} id="row" label="List" description="How" />
  act(() => root.render(row))
  expect(host.textContent).toBe('')
  act(() => kind.receive('w/it'))
  expect(host.textContent).toContain('w/it, not running')
  act(() => {
    kind.offer({ key: 'w/it', title: 'It', path: 'w/page.js' })
  })
  act(() => kind.answer(false))
  expect(host.textContent).toContain('It (w/page.js), not used here')
  act(() => kind.choose('w/it'))
  expect(host.textContent).toContain('It (w/page.js)')
})

it('says in Settings that a part follows the style, or that it is not here', () => {
  const kind = looks()
  act(() =>
    root.render(
      <PartRow kind={kind} id="row" label="List" description="How" />,
    ),
  )
  act(() => kind.followStyle('ade:old'))
  expect(host.textContent).toContain('As the style has it: ade:old')
  act(() => kind.choose('ade:new'))
  expect(host.textContent).not.toContain('As the style has it')
  act(() => kind.choose(null))
  act(() => kind.followStyle('w/away'))
  expect(host.textContent).toContain('w/away, not running')
})

it('can take the one that only stands in from the palette', () => {
  const kind = createPartKind<PartOffer>({
    entry: 'console-test',
    standard: 'ade:own',
  })
  kind.offer({ key: 'ade:own', title: 'Own' })
  kind.offer({ key: 'w/it', title: 'It', path: 'w/page.js' })
  const words = { id: 'list', label: 'List', detail: 'How', keywords: [] }
  const own = () => partCommands(kind, words)[0]
  expect(own().enabled?.()).toBe(false)
  // Another device chose, and nobody has said yes to it here.
  kind.receive('w/it')
  expect(kind.view().wanted).toBe('ade:own')
  expect(own().enabled?.()).toBe(true)
  void own().run()
  expect(kind.view().question).toBeUndefined()
  expect(own().enabled?.()).toBe(false)
})

it('asks one question at a time, and names where the look comes from', () => {
  const kinds = ['one', 'two'].map((entry) => {
    const kind = createPartKind<PartOffer>({
      entry,
      standard: 'ade:own',
    })
    kind.offer({ key: 'ade:own', title: 'Own' })
    kind.offer({ key: 'w/it', title: entry, path: `${entry}/page.js` })
    kind.receive('w/it')
    return kind
  })
  const clock = vi.spyOn(performance, 'now').mockReturnValue(1_000)
  act(() => root.render(<PartQuestion kinds={kinds} />))
  const press = (name: string) =>
    act(() =>
      [...host.querySelectorAll('button')]
        .find((button) => button.textContent === name)
        ?.click(),
    )
  expect(host.textContent).toContain(
    'Another device or program chose one (one/page.js).',
  )
  expect(host.querySelectorAll('[role="status"]')).toHaveLength(1)
  // It came up under the pointer: that press wasn't meant for it.
  press('Use it')
  expect(host.textContent).toContain('chose one (one/page.js)')
  clock.mockReturnValue(1_600)
  press('No')
  expect(kinds[0].view().wanted).toBe('ade:own')
  expect(host.textContent).toContain('chose two (two/page.js)')
  clock.mockReturnValue(2_200)
  press('Use it')
  expect(kinds[1].view().wanted).toBe('w/it')
  expect(host.textContent).toBe('')
})
