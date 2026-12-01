/**
 * ListDetail is a list with a detail: side by side in a wide window, the
 * detail over the list in a compact one. `showDetail` says whether one is open.
 */
import {
  Column,
  createList,
  createSignal,
  defineApp,
  EmptyState,
  Icon,
  List,
  ListDetail,
  ListRow,
  Markdown,
  Page,
  Row,
  Switch,
  Text,
} from '@iii-dev/native-ui'

interface Mail {
  id: number
  from: string
  subject: string
  body: string
  selected: boolean
}

const MAILS: Mail[] = [
  {
    id: 1,
    from: 'Ada Lovelace',
    subject: 'The analytical engine',
    body: 'It might act upon other things **besides number**.',
    selected: false,
  },
  {
    id: 2,
    from: 'Grace Hopper',
    subject: 'A bug in relay 70',
    body: 'First actual case of a bug being found.',
    selected: false,
  },
  {
    id: 3,
    from: 'Alan Turing',
    subject: 'Can machines think?',
    body: 'I propose to consider the question.',
    selected: false,
  },
  { id: 4, from: 'Linus', subject: 'Just a hobby', body: "Won't be big and professional.", selected: false },
]

function Root() {
  const mails = createList<Mail>({ key: 'id', items: MAILS })
  const [open, setOpen] = createSignal<Mail | null>(null)
  const [fill, setFill] = createSignal(false)
  const select = (mail: Mail | null) => {
    const was = open()
    if (was) mails.update(was.id, { selected: false })
    if (mail) mails.update(mail.id, { selected: true })
    setOpen(mail)
  }
  return (
    <Page
      title="Inbox"
      top={
        <Row padding={[4, 16, 8, 16]}>
          <Switch label="listFill (wide only)" checked={fill()} onChange={setFill} />
        </Row>
      }
    >
      <ListDetail
        weight={1}
        listTitle="Messages"
        showDetail={open() !== null}
        listFill={fill()}
        onDismiss={() => select(null)}
        list={
          <List
            source={mails}
            dividers
            templates={[
              (row) => (
                <ListRow
                  title={row.from}
                  subtitle={row.subject}
                  icon="mail"
                  selected={row.selected}
                  onPress={(mail: Mail) => select(mail)}
                />
              ),
            ]}
          />
        }
        detail={
          <Column gap={12} padding={16}>
            <Row gap={10} align="center">
              <Icon name="user-round" size={28} tone="muted" />
              <Column weight={1}>
                <Text role="strong">{open()?.from ?? ''}</Text>
                <Text role="small" tone="muted">
                  {open()?.subject ?? ''}
                </Text>
              </Column>
            </Row>
            <Markdown>{open()?.body ?? ''}</Markdown>
          </Column>
        }
        emptyDetail={<EmptyState icon="inbox" title="No message open" description="Pick one from the list." />}
      />
    </Page>
  )
}

defineApp({ catalog: 2, pages: { root: Root } })
