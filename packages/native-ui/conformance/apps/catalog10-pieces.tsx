/** Catalogue 10: the pieces of a message beside Band: its Head, one thing in one of a few Places, and a Crew. */
import {
  Button,
  Column,
  Crew,
  createSignal,
  defineApp,
  defineMessage,
  Head,
  iii,
  Page,
  Places,
  Text,
  useMessage,
} from '@iii-dev/native-ui'

const LANES = ['todo', 'doing', 'done']

const ticket = defineMessage({
  id: 'ticket',
  of: ['demo::move'],
  params: ({ output }) => output as { key: string; title: string; status: string },
  text: (all) => all.map((t) => `${t.key} ${t.title}`).join(', '),
  view: () => {
    const m = useMessage<typeof ticket>()
    const first = () => m.items()[0]
    const [at, setAt] = createSignal(LANES.indexOf(first().status))
    const move = async (index: number) => {
      await iii.call('demo::move', { key: first().key, status: LANES[index] })
      setAt(index)
    }
    return (
      <Column gap={0}>
        <Head code={first().key} testTag="head" onPress={() => iii.openUrl(`iii://demo/${first().key}`)}>
          <Button small>Follow</Button>
        </Head>
        <Places titles={['To do', 'In progress', 'Done']} at={at()} testTag="places" onSelect={move}>
          <Text>{first().title}</Text>
          <Text role="small" still="Somebody is on it">
            {at() < 2 ? 'Mira is on it' : 'Finished'}
          </Text>
        </Places>
        <Crew
          testTag="crew"
          label={at() < 2 ? '1 of 3 checks passed' : 'All 3 checks passed'}
          items={[
            { label: 'Build' },
            { label: 'Lint', state: at() < 2 ? 'active' : 'done' },
            { label: 'Preview', state: at() < 2 ? 'pending' : 'done' },
          ]}
        />
      </Column>
    )
  },
})

defineApp({ pages: { root: () => <Page title="Tickets" /> }, messages: [ticket] })
