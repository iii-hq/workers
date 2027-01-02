/**
 * The catalogue 7 example: a drawing of eight screens as a worker's page has
 * it, a table of two hundred, then a page per piece with its states, the ones
 * that fail too, each with stable testTags for a host's instrumented tests and
 * screenshots (README.md lists them). What its functions answer is in
 * ../fixtures.mjs, and in dist/ for a host that is not JavaScript.
 */
import { Button, Column, defineApp, iii, Page, Scroll, usePage } from '@iii-dev/native-ui'
import {
  BlocksPage,
  BookPage,
  CardsPage,
  ComparePage,
  canvasWidget,
  FeedPage,
  OutPage,
  PinPage,
  roundWidget,
  SizePage,
  SizesPage,
} from './pieces'
import {
  ChangesPage,
  CheckoutPage,
  LabelsPage,
  PinsPage,
  PlayingPage,
  StatesPage,
  StillPage,
  TablePage,
  ViewPage,
  WidthsPage,
} from './surface'

const PAGES = [
  ['checkout', 'A drawing: 8 screens', CheckoutPage],
  ['table', 'A table: 200 screens', TablePage],
  ['playing', 'A page that plays', PlayingPage],
  ['view', 'Canvas, view', ViewPage],
  ['states', 'Canvas, boards', StatesPage],
  ['pins', 'Canvas, pins', PinsPage],
  ['labels', 'Canvas, labels', LabelsPage],
  ['widths', 'Canvas, widths', WidthsPage],
  ['changes', 'Canvas, what changes', ChangesPage],
  ['still', 'Canvas, still', StillPage],
  ['size', 'A page at its own width', SizePage],
  ['sizes', 'Pages in small boxes', SizesPage],
  ['compare', 'Compare', ComparePage],
  ['book', 'Compare, an open book', BookPage],
  ['blocks', 'Blocks', BlocksPage],
  ['pin', 'Pin', PinPage],
  ['feed', 'Pieces in a List', FeedPage],
  ['cards', 'Pieces in a Card', CardsPage],
  ['out', 'Files that go out', OutPage],
] as const

function Root() {
  const { params } = usePage()
  return (
    <Page title="Catalogue 7" subtitle={iii.env.windowClass === 'wide' ? 'Wide window' : 'Compact window'}>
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
  catalog: 7,
  pages: { root: Root, ...Object.fromEntries(PAGES.map(([page, , component]) => [page, component])) },
  widgets: { round: roundWidget, canvas: canvasWidget },
})
