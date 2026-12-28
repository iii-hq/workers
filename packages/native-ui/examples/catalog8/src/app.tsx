/**
 * The catalogue 8 example: the pages a kanban of projects has (the pulse of
 * all of them, one project, when they land, on a computer and on a phone, the
 * side of a ticket, a board), then a page per piece with its states, the
 * long, the empty and the hostile ones too, each with stable testTags for a
 * host's instrumented tests and screenshots (README.md lists them). What its
 * functions answer is in ../fixtures.mjs, and in dist/ for a host that is not
 * JavaScript.
 *
 * Mounted with `{ now }` (epoch ms), every page is about that moment: a host
 * that fixes its clock there draws the same picture every time.
 */
import { Button, Column, defineApp, iii, Page, Scroll, usePage } from '@iii-dev/native-ui'
import { BoardPage, NextPage, ProjectPage, ProjectTimePage, PulsePage, TicketPage, TimelinePage } from './boards'
import {
  BlocksPage,
  ChartPage,
  FeedPage,
  HeatPage,
  LanesPage,
  ManyPage,
  MeterPage,
  RingPage,
  RoadPage,
  SentencePage,
  SpansPage,
  SpinePage,
  TilesOddPage,
  TilesPage,
} from './pieces'
import { doneWidget, farWidget, landsWidget, milestoneWidget } from './widgets'

const PAGES = [
  ['pulse', 'Every project', PulsePage],
  ['project', 'One project', ProjectPage],
  ['timeline', 'When they land', TimelinePage],
  ['project-time', 'One project, when it lands', ProjectTimePage],
  ['next', 'What lands next, on a phone', NextPage],
  ['ticket', "A ticket's side", TicketPage],
  ['board', 'A board', BoardPage],
  ['ring', 'Ring', RingPage],
  ['road', 'Road', RoadPage],
  ['tiles', 'Tiles', TilesPage],
  ['tiles-odd', 'Tiles, the odd ones', TilesOddPage],
  ['spine', 'Spine', SpinePage],
  ['blocks', 'Blocks', BlocksPage],
  ['meter', 'Meter and Pin', MeterPage],
  ['spans', 'Timeline with spans', SpansPage],
  ['chart', 'Chart', ChartPage],
  ['heat', 'HeatGrid, small', HeatPage],
  ['sentence', 'Sentence that counts', SentencePage],
  ['lanes', 'Lanes, folded', LanesPage],
  ['feed', 'Pieces in a List', FeedPage],
  ['many', 'As much as it takes', ManyPage],
] as const

function Root() {
  const { params } = usePage()
  return (
    <Page title="Catalogue 8" subtitle={iii.env.windowClass === 'wide' ? 'Wide window' : 'Compact window'}>
      <Scroll weight={1}>
        <Column gap={8} padding={16}>
          {PAGES.map(([page, label]) => (
            <Button testTag={`open-${page}`} onPress={() => void iii.nav.push(page, { ...params })}>
              {label}
            </Button>
          ))}
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({
  catalog: 8,
  pages: { root: Root, ...Object.fromEntries(PAGES.map(([page, , component]) => [page, component])) },
  widgets: { far: farWidget, lands: landsWidget, milestone: milestoneWidget, done: doneWidget },
})
