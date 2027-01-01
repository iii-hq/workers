/** Declares nothing and asks the app which catalogue it draws: what the Browser's screens do. */
import { Button, Column, createSignal, defineApp, type IiiError, Image, iii, RemoteScreen, Text } from '../../src/index'

const PNG = 'data:image/png;base64,iVBORw0KGgo='
const MARK = [0.1, 0.2, 0.3, 0.4] as const
const [log, setLog] = createSignal<string[]>([])
const add = (...what: unknown[]) => setLog((l) => [...l, what.join(' ')])
const said = (what: string) => [(v: unknown) => add(what, v), (err: IiiError) => add(what, err.code)] as const

/** As the bundle loads the app hasn't said it yet. */
const early = iii.env.catalog
iii.onEnv((env, changed) => add(`${changed} on ${env.catalog}`))

/** What an SDK that didn't refuse them itself would send. */
function Raw() {
  const { __iiiui_request: request } = globalThis as unknown as {
    __iiiui_request: (method: number, args: object) => Promise<{ opened: boolean }>
  }
  iii.on<{ method: number; args: object }>('demo::on-raw', {}, ({ method, args }) => {
    void request(method, args).then((v) => add('raw', v.opened), said('raw')[1])
  })
  return <Text testTag="log">{log().join(', ')}</Text>
}

const TEXTS = { ask: 'Look at step 3', none: undefined, empty: null, blank: ' \n', long: 'a'.repeat(32_001), number: 3 }

defineApp({
  pages: {
    root: () => (
      <Column>
        <Text testTag="draws">{`${early} then ${iii.env.catalog}`}</Text>
        <RemoteScreen
          testTag="live"
          session="s1"
          foot={iii.env.catalog >= 9 ? 64 : null}
          mark={iii.env.catalog >= 9 ? MARK : null}
          onDrag={iii.env.catalog >= 9 ? (way) => add('drag', way) : undefined}
        />
        <RemoteScreen
          testTag="shown"
          session="s1"
          mode="view"
          onDrag={iii.env.catalog >= 9 ? (way) => add('drag', way) : undefined}
        />
        <Image testTag="step" src={PNG} mark={iii.env.catalog >= 9 ? MARK : null} />
        {Object.entries(TEXTS).map(([name, text]) => (
          <Button
            testTag={name}
            text={name}
            onPress={() => void iii.chat.open('s7', { text: text as string }).then(...said(name))}
          />
        ))}
        <Text testTag="log">{log().join(', ')}</Text>
      </Column>
    ),
    raw: Raw,
  },
})
