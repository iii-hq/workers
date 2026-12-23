/**
 * The catalogue 6 example: two boards (a pull request's artifact, somebody
 * else's computer), then a page per piece with its states, the ones that
 * fail too, each with stable testTags for a host's instrumented tests and
 * screenshots (README.md lists them). What its functions answer is in
 * ../fixtures.mjs, and in dist/ for a host that is not JavaScript.
 *
 * Mounted with `{ now }` (epoch ms), every page is about that moment, as
 * examples/catalog5.
 */
import { Button, Column, defineApp, iii, Page, Scroll, usePage } from '@iii-dev/native-ui'
import { ArtifactBoard, ComputerBoard } from './boards'
import {
  BarsPage,
  ChatPage,
  DetailsPage,
  FeedPage,
  HoldPage,
  KeysPage,
  lastClick,
  MicPage,
  PatchPage,
  RowsPage,
  SnapDownPage,
  SnapPage,
  TimePage,
  WordsPage,
} from './doing'
import { HtmlPage, ImagePage, MarkdownPage, ReportPage, ScreenPage, VideoPage, ZoomPage } from './media'

const PAGES = [
  ['artifact', 'A pull request’s artifact', ArtifactBoard],
  ['computer', 'Somebody else’s computer', ComputerBoard],
  ['image', 'Image', ImagePage],
  ['zoom', 'Image, enlarged', ZoomPage],
  ['screen', 'RemoteScreen, enlarged', ScreenPage],
  ['snap', 'Scroll with snap', SnapPage],
  ['snap-down', 'Scroll with snap, down', SnapDownPage],
  ['markdown', 'Markdown with pictures', MarkdownPage],
  ['video', 'Video', VideoPage],
  ['report', 'HtmlView, a report', ReportPage],
  ['html', 'HtmlView, small ones', HtmlPage],
  ['words', 'Diff, words', WordsPage],
  ['patch', 'CodeView, a patch', PatchPage],
  ['rows', 'DataGrid, marked rows', RowsPage],
  ['bars', 'Chart, what is ahead', BarsPage],
  ['time', 'A clock, and a muted track', TimePage],
  ['details', 'A figure, a name, tones', DetailsPage],
  ['hold', 'Hold', HoldPage],
  ['keys', 'Page shortcuts', KeysPage],
  ['chat', 'The Chat', ChatPage],
  ['mic', 'The microphone', MicPage],
  ['feed', 'Pieces in a List', FeedPage],
] as const

function Root() {
  const { params } = usePage()
  return (
    <Page title="Catalogue 6" subtitle={iii.env.windowClass === 'wide' ? 'Wide window' : 'Compact window'}>
      <Scroll weight={1}>
        <Column gap={8} padding={16}>
          {PAGES.map(([page, label]) => (
            <Button testTag={`open-${page}`} onPress={() => void iii.nav.push(page, { ...params })}>
              {label}
            </Button>
          ))}
          <Button
            testTag="open-sealed"
            kind="outline"
            onPress={() => void iii.nav.push('report', { ...params, name: 'sealed.html' })}
          >
            HtmlView, what it can’t do
          </Button>
          <Button
            testTag="open-stuck"
            kind="outline"
            onPress={() => void iii.nav.push('report', { ...params, name: 'stuck.html' })}
          >
            HtmlView, one that stops answering
          </Button>
        </Column>
      </Scroll>
    </Page>
  )
}

defineApp({
  catalog: 6,
  pages: { root: Root, ...Object.fromEntries(PAGES.map(([page, , component]) => [page, component])) },
  widgets: { 'last-click': lastClick },
})
