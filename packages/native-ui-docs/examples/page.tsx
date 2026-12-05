/**
 * Page is a card of the app: a top bar with the `title`, `subtitle` and
 * `actions`, a `top` and a `bottom` slot around the body. Pushed pages get Back; modal ones an X.
 */
import {
  Button,
  Column,
  createSignal,
  defineApp,
  For,
  IconButton,
  iii,
  Page,
  type PageRef,
  Row,
  Scroll,
  Segmented,
  Text,
  TextField,
  usePage,
} from '@iii-dev/native-ui'

function Root() {
  const [tab, setTab] = createSignal(0)
  const [draft, setDraft] = createSignal('')
  const [sent, setSent] = createSignal<string[]>([])
  const [result, setResult] = createSignal('')
  const send = () => {
    if (!draft().trim()) return
    setSent([...sent(), draft().trim()])
    setDraft('')
  }
  const open = async (page: string) => {
    const answer = await iii.nav.push(page, { from: 'root' })
    setResult(answer === null ? `${page}: closed with Back` : `${page}: ${JSON.stringify(answer)}`)
  }
  return (
    <Page
      title="Page"
      subtitle={`${sent().length} notes`}
      actions={
        <>
          <IconButton icon="search" label="Search" />
          <IconButton icon="ellipsis-vertical" label="More" />
        </>
      }
      top={
        <Row padding={[4, 16, 8, 16]}>
          <Segmented options={['Notes', 'Pages']} selected={tab()} onSelect={setTab} />
        </Row>
      }
      bottom={
        <Row padding={[8, 16]} gap={8} align="center">
          <TextField weight={1} placeholder="Write a note" value={draft()} onChange={setDraft} onSubmit={send} />
          <IconButton icon="send" label="Send" onPress={send} />
        </Row>
      }
    >
      <Scroll weight={1}>
        <Column gap={10} padding={16}>
          {tab() === 0 ? (
            <Column gap={6}>
              <Text role="small" tone="muted">
                The bottom slot stays above the keyboard.
              </Text>
              <For each={sent()}>{(note) => <Text>{note}</Text>}</For>
            </Column>
          ) : (
            <Column gap={8}>
              <Button icon="arrow-right" onPress={() => void open('detail')}>
                Push a page
              </Button>
              <Button icon="square-plus" kind="outline" onPress={() => void open('modal')}>
                Open a modal page
              </Button>
              <Text role="small" tone="muted">
                {result() || 'Each page resolves its push with a result.'}
              </Text>
            </Column>
          )}
        </Column>
      </Scroll>
    </Page>
  )
}

function Detail(props: { page: PageRef }) {
  const page = usePage()
  return (
    <Page title="Detail" subtitle={`params: ${JSON.stringify(props.page.params)}`} subtitleMono>
      <Column gap={10} padding={16}>
        <Text>A pushed page has Back in its top bar.</Text>
        <Button kind="primary" onPress={() => page.pop({ picked: 'yes' })}>
          Pop with a result
        </Button>
      </Column>
    </Page>
  )
}

function Modal() {
  const page = usePage()
  return (
    <Page
      title="Modal page"
      actions={
        <Button small kind="ghost" onPress={() => page.pop('saved')}>
          Save
        </Button>
      }
    >
      <Column gap={10} padding={16}>
        <Text>A modal page has an X instead of Back.</Text>
      </Column>
    </Page>
  )
}

defineApp({
  catalog: 1,
  pages: { root: Root, detail: Detail, modal: { component: Modal, modal: true } },
})
