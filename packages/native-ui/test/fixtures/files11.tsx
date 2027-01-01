/** Asks the person for files, sends them and drops them, and declares no catalogue: its params say what is asked and where they go. */
import {
  Button,
  Column,
  createSignal,
  defineApp,
  defineMessage,
  defineWidget,
  type IiiError,
  iii,
  type PickedFile,
  Text,
  Widget,
} from '../../src/index'

const [log, setLog] = createSignal<string[]>([])
const say = (line: string) => setLog([...log(), line])
const failed = (what: string) => (err: IiiError) => say(`${what} ${err.code}`)
let files: PickedFile[] = []

/** Whatever the test asks for goes on as it is, a mistake too. */
type Asked = any

async function pick(options: Asked) {
  await iii.files.pick(options).then((picked) => {
    files = picked.files
    say(`picked ${JSON.stringify(picked)}`)
  }, failed('pick'))
}

async function send(at: number, to: Asked) {
  const file = files[at]
  const onProgress = (part: number) => {
    say(`${file.id} at ${part}`)
    if (to.stumbles) throw new Error('onProgress stumbles')
  }
  await file
    .sendTo(to, { onProgress })
    .then((answer) => say(`${file.id} ${JSON.stringify(answer)}`), failed(String(file.id)))
}

/** The host's own answers, for the test: what the SDK doesn't look at (`rawRequests`). */
const { __iiiui_request: ask } = globalThis as Asked
if (ask) {
  iii.on('demo::raw', {}, ({ method, args }: Asked) => {
    ask(method, args).catch(() => {})
  })
}

defineApp({
  pages: {
    root: ({ params: { options, to } }: Asked) => (
      <Column>
        <Button testTag="pick" onPress={() => pick(options)}>
          Choose
        </Button>
        <Button testTag="twice" onPress={() => Promise.all([pick(options), pick(options)])}>
          Choose twice
        </Button>
        <Button testTag="touch" onPress={() => {}}>
          Nothing
        </Button>
        <Button testTag="leave" onPress={() => iii.nav.push('other')}>
          Leave
        </Button>
        {[0, 1, 2].map((at) => (
          <Column>
            <Button testTag={`send-${at}`} onPress={() => send(at, to ?? { fn: 'demo::add', args: { data: '$data' } })}>
              Send
            </Button>
            <Button testTag={`drop-${at}`} onPress={() => files[at].drop()}>
              Drop
            </Button>
          </Column>
        ))}
        <Text testTag="log">{log().join('\n')}</Text>
      </Column>
    ),
    other: () => <Text>Other</Text>,
  },
  messages: [
    defineMessage({
      id: 'kept',
      of: ['demo::put'],
      reads: ['demo::look'],
      params: () => ({}),
      text: () => 'Kept',
      view: () => (
        <Button testTag="message-pick" onPress={() => pick({})}>
          Choose
        </Button>
      ),
    }),
  ],
  widgets: {
    ask: defineWidget({
      title: 'Ask',
      icon: 'file',
      sizes: ['M'],
      view: () => (
        <Widget>
          <Button testTag="widget-pick" onPress={() => pick({})}>
            Choose
          </Button>
          <Text testTag="widget-log">{log().join('\n')}</Text>
        </Widget>
      ),
    }),
    near: defineWidget({
      title: 'Near',
      icon: 'file',
      places: ['context'],
      context: { of: 'demo::near', reads: ['demo::look'] },
      text: () => 'Near',
      view: () => (
        <Widget>
          <Button testTag="context-pick" onPress={() => pick({})}>
            Choose
          </Button>
        </Widget>
      ),
    }),
  },
})
