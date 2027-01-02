/**
 * Catalogue 14: a List that the app orders, whose arrows choose, that marks several items and takes some of them onto a
 * folder; the start of another List, reached by a divider; a request that brings an item into view, one that saves files;
 * and a FileView that knows where the pictures of a Markdown are. It uses nothing of catalogue 13.
 */
import {
  Button,
  Column,
  createList,
  createSignal,
  defineApp,
  FileView,
  iii,
  List,
  type ListOrder,
  ListRow,
  type NodeRef,
  Page,
  Row,
  Text,
} from '@iii-dev/native-ui'

interface File {
  key: string
  name: string
  size?: number
  /** 0 for a folder, which is first in either direction. */
  file: number
  into: boolean
}
const folder = (name: string): File => ({ key: `${name}/`, name, file: 0, into: true })
const file = (name: string, size: number): File => ({ key: name, name, size, file: 1, into: false })

const BY_NAME: readonly ListOrder[] = [{ field: 'file' }, { field: 'name' }]
const BY_SIZE: readonly ListOrder[] = [{ field: 'file' }, { field: 'size', dir: 'desc' }, { field: 'name' }]

function Root() {
  const source = createList<File>({
    key: 'key',
    items: [file('week-10.pdf', 90), file('week-2.pdf', 400), folder('invoices'), file('Notes.md', 12)],
  })
  const beside = createList<File>({ key: 'key', items: [file('quay.png', 30)] })
  const [order, setOrder] = createSignal(BY_NAME)
  const [marked, setMarked] = createSignal<readonly (string | number)[]>([])
  const [at, setAt] = createSignal<string | number | null>(null)
  const [width, setWidth] = createSignal(240)
  const [said, setSaid] = createSignal('')
  const names = () => marked().map(String)
  let list: NodeRef | undefined
  const make = async () => {
    source.splice(0, 0, file('week-3.pdf', 7))
    const shown = (key: string) => (list ? iii.ui.reveal(list, key) : false)
    setSaid(`shown ${await shown('week-3.pdf')}, ${await shown('lost.pdf')}`)
  }
  const save = async () => {
    const opened = await iii.openUrl(`iii://${iii.app.ns}/week/?save=downloads`, { files: names() })
    setSaid(`saving ${opened}`)
  }
  return (
    <Page title="Week">
      <Row>
        <List
          ref={list}
          testTag="files"
          source={source}
          width={width()}
          follow
          order={order()}
          typeAhead="name"
          checked={marked()}
          dragGroup="files"
          dropField="into"
          resize={[160, 480]}
          onSelect={setAt}
          onCheck={setMarked}
          onCommit={setWidth}
          onDrop={(key, index, _source, onto) => {
            for (const k of onto?.keys ?? []) if (!onto?.copy) source.remove(k)
            setSaid(`${key} ${index} ${onto?.keys.join('+')} onto ${onto?.key}${onto?.copy ? ', a copy' : ''}`)
          }}
          templates={[(row) => <ListRow title={row.name} titleCut="middle" onPress={(f: File) => setAt(f.key)} />]}
        />
        <List
          testTag="beside"
          source={beside}
          dragGroup="files"
          dropField="into"
          onDrop={(_key, _index, _source, onto) => setSaid(`${onto?.keys.join('+')} into ${onto?.key}`)}
          templates={[(row) => <ListRow title={row.name} />]}
        />
        <FileView
          testTag="file"
          file={{ fn: `${iii.app.ns}::read`, payload: { key: 'week/Notes.md' }, key: 'v1' }}
          name="Notes.md"
          nearby={{
            fn: `${iii.app.ns}::read`,
            payload: {},
            field: 'key',
            folder: 'week/',
            address: 'iii://demo/acme/',
          }}
        />
      </Row>
      <Column>
        <Text testTag="said" text={said()} />
        <Text testTag="at" text={String(at())} />
        <Button testTag="by-size" onPress={() => setOrder(BY_SIZE)}>
          By size
        </Button>
        <Button testTag="make" onPress={make}>
          New file
        </Button>
        <Button testTag="save" onPress={save}>
          Download
        </Button>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 14, without: [13], pages: { root: Root } })
