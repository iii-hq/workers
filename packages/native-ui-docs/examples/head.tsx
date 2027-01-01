/**
 * Head is the first line of a message of the Chat that is about a thing with
 * a name: the worker's glyph and name, the thing's own name as a link, and
 * one small control.
 */
import {
  Button,
  Column,
  createSignal,
  defineApp,
  defineMessage,
  Head,
  iii,
  Page,
  Text,
  useMessage,
} from '@iii-dev/native-ui'

const order = defineMessage({
  id: 'order',
  of: ['docs::order'],
  params: ({ output }) => output as { id: string; what: string } | null,
  text: (all) => all.map((o) => `Order ${o.id}: ${o.what}`).join('. '),
  view: () => {
    const m = useMessage<typeof order>()
    const first = () => m.items()[0]
    const [follows, setFollows] = createSignal(false)
    return (
      <Column>
        <Head code={first().id} onPress={() => iii.openUrl(`iii://docs/${first().id}`)}>
          <Button small onPress={() => setFollows(!follows())}>
            {follows() ? 'Following' : 'Follow'}
          </Button>
        </Head>
        <Text padding={[2, 16, 16, 16]}>{first().what}</Text>
      </Column>
    )
  },
})

defineApp({ pages: { root: () => <Page title="Orders" /> }, messages: [order] })
