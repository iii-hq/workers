/** Catalogue 10: a message of the Chat over two functions, with a Band, in an app whose pages need catalogue 1. */
import {
  Band,
  Button,
  Column,
  defineApp,
  defineMessage,
  For,
  Icon,
  Image,
  iii,
  Page,
  Text,
  useMessage,
} from '@iii-dev/native-ui'

const kept = defineMessage({
  id: 'kept',
  of: ['demo::put', 'demo::finish'],
  reads: ['demo::read'],
  params: ({ input, output }) => {
    const size = (output as { size?: number } | null)?.size
    return typeof input.key === 'string' ? { key: input.key, size: size ?? 0 } : null
  },
  text: (files) => (files.length === 1 ? `Kept ${files[0].key}` : `Kept ${files.length} files`),
  view: () => {
    const m = useMessage<typeof kept>()
    return (
      <Column>
        <For each={m.items()}>
          {(f) => {
            // Without the stack, which is another one in every build.
            if (f.key === 'broken') throw Object.assign(new Error('no picture of it'), { stack: '' })
            return <Image file={{ fn: 'demo::read', payload: { key: f.key } }} aspect={1.5} fit="cover" />
          }}
        </For>
        <Band gap={8} padding={16} testTag="band">
          <Icon name="database" />
          <Text role="strong" testTag="name">
            {m.items()[0].key}, {m.width()} wide
          </Text>
          <Button kind="primary" testTag="open" onPress={() => iii.openUrl(`iii://demo/${m.items()[0].key}`)}>
            Open
          </Button>
        </Band>
      </Column>
    )
  },
})

defineApp({ pages: { root: () => <Page title="Files" /> }, messages: [kept] })
