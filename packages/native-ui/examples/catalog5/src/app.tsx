/**
 * The catalogue 5 example: two boards (time, data) with a card per piece,
 * then a page per piece with its states, the long and the empty ones too,
 * each with stable testTags for a host's instrumented tests and screenshots
 * (README.md lists them). It calls no engine function, so a host loads it
 * without a worker.
 *
 * Mounted with `{ now }` (epoch ms), every page is about that moment: a
 * host that fixes its clock there draws the same picture every time.
 */
import { Button, Column, defineApp, iii, Page, Scroll, usePage } from '@iii-dev/native-ui'
import { DataBoard, TimeBoard } from './boards'
import { DiffPage, FlowPage, GridPage, TreemapPage, ValuePage } from './data'
import { ChartPage, FeedPage, MeterPage, RowsPage, StatPage } from './older'
import { CountdownPage, DialPage, HeatGridPage, PickerPage, SentencePage, SliderPage, TimelinePage } from './time'

const PAGES = [
  ['time', 'Time, all of it', TimeBoard],
  ['data', 'Data, all of it', DataBoard],
  ['countdown', 'Countdown', CountdownPage],
  ['timeline', 'Timeline', TimelinePage],
  ['dial', 'Dial', DialPage],
  ['heatgrid', 'HeatGrid', HeatGridPage],
  ['sentence', 'Sentence', SentencePage],
  ['picker', 'TimePicker', PickerPage],
  ['slider', 'Slider', SliderPage],
  ['value', 'ValueView', ValuePage],
  ['diff', 'Diff', DiffPage],
  ['grid', 'DataGrid', GridPage],
  ['treemap', 'Treemap', TreemapPage],
  ['flow', 'Flow', FlowPage],
  ['chart', 'Chart bars', ChartPage],
  ['stat', 'Stat with a control', StatPage],
  ['rows', 'ListRow and Divider', RowsPage],
  ['meter', 'Meter', MeterPage],
  ['feed', 'A feed (List template)', FeedPage],
] as const

function Root() {
  const { params } = usePage()
  return (
    <Page title="Catalogue 5" subtitle={iii.env.windowClass === 'wide' ? 'Wide window' : 'Compact window'}>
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
  catalog: 5,
  pages: { root: Root, ...Object.fromEntries(PAGES.map(([page, , component]) => [page, component])) },
})
