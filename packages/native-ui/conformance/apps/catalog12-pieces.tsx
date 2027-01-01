/**
 * Catalogue 12: a Mosaic of FileFaces with a label and buttons on a black Band, in a Page with something beside its title;
 * and a page with one file, whole.
 */
import {
  Band,
  Button,
  CATALOG_VERSION,
  Column,
  createList,
  createSignal,
  defineApp,
  FileFace,
  FileView,
  iii,
  Mosaic,
  type MosaicRule,
  Page,
  Segmented,
  Text,
} from '@iii-dev/native-ui'

interface Item {
  key: string
  name: string
  mime?: string
  size: number
  file: { fn: string; payload: { key: string }; key: string }
  over?: { title: string; detail?: string }
}
const item = (name: string, size: number, more: Partial<Item> = {}): Item => ({
  key: name,
  name,
  size,
  file: { fn: 'demo::read', payload: { key: name }, key: `${name}-1` },
  ...more,
})

const RULE: MosaicRule = {
  columns: 12,
  first: [
    [0, 0, 8, 4],
    [8, 0, 4, 2],
    [8, 2, 4, 2],
  ],
  rows: [[4, 4, 4]],
  high: 2,
  row: { of: 8, min: 88 },
}
const PHONE: MosaicRule = { columns: 2, first: [[0, 0, 2, 2]], rows: [[1, 1]], high: 1, row: { ratio: 1 }, gap: 3 }

const files = createList<Item>({
  key: 'key',
  items: [
    item('kyoto.png', 48_210, { mime: 'image/png' }),
    item('orders.csv', 940),
    item('nightly-118.log', 88_000, { over: { title: '+48', detail: 'nightly' } }),
    item('harbour.mp3', 1_536_878),
  ],
})

const REPORTS = ['week-51.pdf', 'week-52.pdf', 'week-53.pdf']
const [at, setAt] = createSignal(1)
const [failure, setFailure] = createSignal('')

const [lead, setLead] = createSignal<string | null>(null)
const [opened, setOpened] = createSignal('')

defineApp({
  catalog: CATALOG_VERSION,
  pages: {
    root: () => (
      <Page title="Files" titleEnd={<Segmented options={['Latest', 'Folders']} testTag="ways" />}>
        <Mosaic
          testTag="wall"
          filesTo={`iii://${iii.app.ns}/in/`}
          source={files}
          wide={RULE}
          narrow={PHONE}
          lead={lead()}
          arrived={{ one: '1 new file', many: '{n} new files' }}
          onSelect={(key) => setLead(String(key))}
          onOpen={(key) => setOpened(String(key))}
          onLongPress={(key) => void iii.ui.toast(`Menu of ${key}`)}
          piece={(row) => (
            <FileFace name={row.name} mime={row.mime} size={row.size} file={row.file} over={row.over} testTag="face" />
          )}
          label={(row) => (
            <Band ground="black" alignSelf="start" padding={[10, 14, 10, 14]}>
              <Text role="strong" text={row.name} maxLines={1} />
            </Band>
          )}
          actions={() => (
            <Band ground="black">
              <Button kind="ghost" small testTag="open" onPress={(f: Item) => setOpened(f.key)}>
                Open
              </Button>
            </Band>
          )}
          empty={<Text>No files yet</Text>}
          footer={<Text testTag="opened">{opened()}</Text>}
        />
        <Column height={120}>
          <FileFace name="palette.json" file={{ fn: 'demo::read', payload: { key: 'palette.json' } }} testTag="alone" />
        </Column>
        <Button
          testTag="bring"
          visible={iii.env.sendsFiles}
          onPress={() => void iii.openUrl(`iii://${iii.app.ns}/in/?upload=files`)}
        >
          Bring a file
        </Button>
        <Button testTag="new" onPress={() => files.splice(0, 0, item('harbour.png', 9_100))}>
          One more
        </Button>
      </Page>
    ),
    report: () => (
      <Page title={REPORTS[at()]}>
        <FileView
          testTag="report"
          weight={1}
          name={REPORTS[at()]}
          mime="application/pdf"
          size={48_210 + at()}
          file={{ fn: 'demo::read', payload: { key: REPORTS[at()] }, key: `${REPORTS[at()]}-1` }}
          more={{ before: at() > 0, after: at() < REPORTS.length - 1 }}
          onStep={(by) => setAt(at() + by)}
          onError={setFailure}
          none={<Text>Nothing to show</Text>}
        />
        <Text testTag="failure">{failure()}</Text>
      </Page>
    ),
  },
})
