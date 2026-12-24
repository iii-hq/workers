/** Declares catalogue 6 and uses what catalogue 7 added. */
import {
  Blocks,
  Button,
  Canvas,
  Column,
  Compare,
  createSignal,
  defineApp,
  HtmlView,
  type IiiError,
  iii,
  Pin,
  Text,
} from '../../src/index'

const file = { fn: 'demo::file', key: 'k1' }
const [log, setLog] = createSignal<string[]>([])
const add = (...what: unknown[]) => setLog((l) => [...l, what.join(' ')])
const said = (what: string) => [() => add(what), (err: IiiError) => add(what, err.code)] as const

/** What an SDK that didn't refuse them itself would send. */
function Raw() {
  const { __iiiui_request: request } = globalThis as unknown as {
    __iiiui_request: (method: number, args: object) => Promise<unknown>
  }
  iii.on<{ method: number; args: object }>('demo::on-raw', {}, ({ method, args }) => {
    void request(method, args).then(...said('raw'))
  })
  return (
    <Column>
      <Button testTag="touch" text="Touch" onPress={() => {}} />
      <Text testTag="log">{log().join(', ')}</Text>
    </Column>
  )
}

defineApp({
  catalog: 6,
  pages: {
    root: () => (
      <Column>
        <Canvas label="Checkout, 1 screen" boards={[{ id: 'cart', x: 0, y: 0, w: 390, h: 844 }]} />
        <Compare label="Payment" before={file} after={file} />
        <Blocks label="1 of 2 is drawn" items={[{}, { state: 'todo' }]} />
        <Pin n={1} />
        <HtmlView
          label="Checkout"
          html="<p>28 orders</p>"
          page={{ w: 390 }}
          resize={{ min: 320, max: 1440 }}
          fold
          cover={file}
          onFrame={() => {}}
          onEnd={() => {}}
        />
        <Button
          testTag="copy"
          text="Copy"
          onPress={() => void iii.clipboard.writeFile(file, 'image').then(...said('copy'))}
        />
        <Button
          testTag="share"
          text="Share"
          onPress={() => void iii.share({ file, filename: 'cart.png' }).then(...said('share'))}
        />
        <Button
          testTag="save"
          text="Save"
          onPress={() => void iii.saveFile({ file, filename: 'cart.png' }).then(...said('save'))}
        />
        <Text testTag="log">{log().join(', ')}</Text>
      </Column>
    ),
    raw: Raw,
  },
})
