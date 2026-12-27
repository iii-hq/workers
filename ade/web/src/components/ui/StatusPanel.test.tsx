// @vitest-environment jsdom

import { renderToStaticMarkup } from 'react-dom/server'
import { expect, it } from 'vitest'
import { StatusPanel } from './StatusPanel'

const draw = (panel: React.ReactElement) => {
  const box = document.createElement('div')
  box.innerHTML = renderToStaticMarkup(panel)
  return box.firstElementChild as HTMLElement
}

// Prevents: a limit that reads like an outage, with the whole card red.
it('keeps the colour on the icon when it is quiet', () => {
  const loud = draw(<StatusPanel variant="alert" icon="!" headline="Down" />)
  expect(loud.className).toContain('bg-alert-muted')

  const quiet = draw(
    <StatusPanel variant="alert" quiet icon="!" headline="At its limit" />,
  )
  expect(quiet.className).not.toContain('bg-alert-muted')
  expect(quiet.querySelector('[aria-hidden]')?.className).toContain(
    'text-alert',
  )
  expect(quiet.textContent).toBe('!At its limit')
})

// Prevents: an empty gap under the words while there is nothing to choose, and
// a chip or an X that takes its width from everything under it.
it('draws what belongs to it under the words and the action, and only when there is some', () => {
  const later: React.ReactNode = null
  const rows = (children: React.ReactNode) =>
    Array.from(
      draw(
        <StatusPanel headline="Ready" action={<button type="button">X</button>}>
          {children}
        </StatusPanel>,
      ).lastElementChild?.children ?? [],
      (row) => row.textContent,
    )
  expect(rows([later, false])).toEqual(['ReadyX'])
  expect(
    rows([
      later,
      <button key="open" type="button">
        Open setup
      </button>,
    ]),
  ).toEqual(['ReadyX', 'Open setup'])
})

// Prevents: a corner card that each caller lifts off the page in its own way.
it('is lifted off the page when it floats', () => {
  expect(
    draw(<StatusPanel variant="alert" floating headline="Failed" />).className,
  ).toMatch(/bg-alert-muted.*shadow-floating/)
  const card = draw(<StatusPanel quiet floating headline="Setup" />).className
  expect(card).toContain('bg-popover')
  expect(card).not.toContain('bg-card ')
})

// Prevents: a card in a card, each with an edge of its own.
it('leaves fill and edge to the card it stands in', () => {
  const { className } = draw(<StatusPanel quiet bare headline="Failed" />)
  expect(className).not.toMatch(/bg-|ring-|rounded/)
})

// Prevents: a long path in an error that widens a narrow picker.
it('wraps a word that is longer than the panel', () => {
  const panel = draw(<StatusPanel headline="/a/long/path" detail="/another" />)
  expect(
    panel.querySelectorAll('[class*="overflow-wrap:anywhere"]'),
  ).toHaveLength(2)
})
