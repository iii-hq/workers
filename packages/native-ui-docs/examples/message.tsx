/**
 * A message of the Chat: what the iii app draws in a conversation where
 * `reports::render` ran, whoever ran it. All the reports of one answer are
 * one message. Its view gives what is inside the frame: here the cover of
 * the first, edge to edge, and a Band with its name and its buttons.
 */
import {
  Band,
  Button,
  Column,
  defineApp,
  defineMessage,
  Icon,
  Image,
  iii,
  Page,
  Row,
  Show,
  Text,
  useMessage,
} from '@iii-dev/native-ui'

const report = defineMessage({
  id: 'report',
  of: ['docs::render'],
  params: ({ input, output }) => {
    const made = output as { id?: string; pages?: number } | null
    return made?.id ? { id: made.id, name: String(input.name), pages: made.pages ?? 0 } : null
  },
  text: (all) => (all.length === 1 ? `Made ${all[0].name}` : `Made ${all.length} reports`),
  view: () => {
    const m = useMessage<typeof report>()
    const first = () => m.items()[0]
    const address = () => `iii://docs/${first().id}`
    return (
      <Column gap={0}>
        <Image file={{ fn: 'docs::cover', payload: { id: first().id } }} aspect={1.6} fit="cover" />
        <Band padding={16}>
          <Row gap={12} align="center">
            <Icon name="file-text" />
            <Column gap={2} weight={1}>
              <Text role="strong" maxLines={1}>
                {m.items().length === 1 ? first().name : `${m.items().length} reports`}
              </Text>
              <Text role="small">{first().pages} pages</Text>
            </Column>
            {/* Narrow, as on a phone: one button is enough. */}
            <Show when={m.width() >= 420}>
              <Button onPress={() => iii.clipboard.writeText(address())}>Copy link</Button>
            </Show>
            <Button kind="primary" onPress={() => iii.openUrl(address())}>
              Open
            </Button>
          </Row>
        </Band>
      </Column>
    )
  },
})

defineApp({ pages: { root: () => <Page title="Reports" /> }, messages: [report] })
