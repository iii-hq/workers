/** Messages of the Chat (catalogue 10): one that waits for the end of its calls, one drawn from the start, one that fails. */
import {
  Band,
  Button,
  Column,
  createSignal,
  defineApp,
  defineMessage,
  defineWidget,
  For,
  iii,
  onCleanup,
  Page,
  Show,
  Text,
  TextField,
  useMessage,
  useSurface,
  Video,
  Widget,
} from '@iii-dev/native-ui'

function Place() {
  const s = useSurface()
  return (
    <Text testTag="place">
      {s.place} {s.width()} {s.session ?? 'none'}
    </Text>
  )
}

const file = defineMessage({
  id: 'file',
  of: ['demo::put', 'demo::finish'],
  reads: ['demo::bytes'],
  params: ({ fn, input, output }) => {
    if (input.key === 'boom') throw new Error('no such key')
    if (typeof input.key !== 'string') return null
    const size = (output as { size?: number } | null)?.size
    return { key: input.key, size: size ?? null, by: fn.slice(6), body: String(input.body ?? '').length }
  },
  text: (files) => {
    if (files[0].key === 'mute') return ''
    return files.length === 1 ? `Kept ${files[0].key}` : `Kept ${files.length} files`
  },
  view: () => {
    const m = useMessage<typeof file>()
    const [open, setOpen] = createSignal(false)
    return (
      <Column gap={0}>
        <For each={m.items()}>
          {(f) => {
            if (f.key === 'broken') throw new Error('a view that throws')
            return (
              <Text testTag={`file-${f.key}`}>
                {f.key} {f.size ?? '?'} {f.by} {f.body}
              </Text>
            )
          }}
        </For>
        <Video src={{ fn: 'demo::bytes' }} label="The recording" testTag="video" onTime={() => {}} />
        <Band padding={16} testTag="band">
          <Place />
          <Show when={open()}>
            <Text>opened</Text>
          </Show>
          <Button
            testTag="open"
            onPress={async () => {
              setOpen(true)
              await iii.openUrl(`iii://demo/${m.items()[0].key}`)
            }}
          >
            Open
          </Button>
          <Button testTag="keep" onPress={() => iii.call('demo::keep', {}).catch((e) => iii.reportError(e))}>
            Keep
          </Button>
          <Button testTag="copy" onPress={() => iii.clipboard.writeText(m.items()[0].key)}>
            Copy
          </Button>
          <Button testTag="web" onPress={() => iii.openUrl('https://acme.test').catch((e) => iii.reportError(e))}>
            Web
          </Button>
        </Band>
      </Column>
    )
  },
})

const job = defineMessage({
  id: 'job',
  of: ['demo::run'],
  when: 'started',
  params: ({ input, state }) => ({ name: String(input.name), over: state === 'done' }),
  reads: ['demo::state'],
  text: ([job]) => `${job.name} ${job.over ? 'ran' : 'runs'}`,
  view: () => {
    const m = useMessage<typeof job>()
    const [state, setState] = createSignal('')
    iii.call<string>('demo::state', {}).then(setState, (e) => iii.reportError(e))
    iii.call('demo::keep', {}).catch((e) => iii.reportError(e))
    return (
      <Text testTag="job">
        {m.items().length} jobs {state()}
      </Text>
    )
  },
})

iii.on('demo::on-copy', {}, () => {
  iii.clipboard.writeText('nobody asked').catch((e) => iii.reportError(e))
})

iii.on('demo::on-open', {}, () => {
  iii.openUrl('iii://demo/late').catch((e) => iii.reportError(e))
})

const place = defineWidget({
  title: 'Place',
  icon: 'box',
  sizes: ['M'],
  view: () => (
    <Widget>
      <Place />
    </Widget>
  ),
})

/** What somebody wrote is saved as the page closes. */
function Root() {
  const [note, setNote] = createSignal('')
  onCleanup(() => {
    if (note()) iii.call('demo::keep', { note: note() }).catch(() => {})
  })
  return (
    <Page title="Demo">
      <TextField value={note()} onChange={setNote} testTag="note" />
    </Page>
  )
}

defineApp({ pages: { root: Root }, widgets: { place }, messages: [file, job] })
