/** Catalogue 6's edges: what the SDK and the test host do around pictures, holds, keys, boxes, the Chat and the microphone. */
import {
  Button,
  Chart,
  Column,
  createList,
  createSignal,
  DataGrid,
  defineApp,
  defineWidget,
  HtmlView,
  type IiiError,
  Image,
  iii,
  itemHandler,
  List,
  ListDetail,
  Markdown,
  type MicRecording,
  Page,
  RemoteScreen,
  Scroll,
  Sheet,
  Text,
  Video,
  Waveform,
  Widget,
} from '../../src/index'

const [log, setLog] = createSignal<string[]>([])
const add = (line: string) => setLog((l) => [...l, line])
const failed = (what: string) => (err: IiiError) => add(`${what} ${err.code}`)

interface Order {
  id: string
  total: number
}
const ORDERS: Order[] = ['a', 'b', 'c', 'd'].map((id, i) => ({ id, total: i }))
const REPORT =
  '<h1>Orders lost</h1><a href="https://acme.test/orders?day=1&amp;all=1">all</a> <a href="#total">total</a>'

function Root() {
  const orders = createList<Order>({ key: 'id', items: ORDERS })
  const pictures = createList({ key: 'id', items: [{ id: 'p1', src: '' }] })
  const [checked, setChecked] = createSignal<string[]>(['b', 'hidden'])
  const [sheet, setSheet] = createSignal(false)
  const [detail, setDetail] = createSignal(false)
  let recording: MicRecording | undefined

  iii.on('demo::on-step', {}, (step) => {
    switch (step) {
      case 'sheet':
        return setSheet(true)
      case 'detail':
        return setDetail(true)
      case 'only-c':
        return orders.set(ORDERS.filter((o) => o.id === 'c'))
      case 'send':
        return void recording?.sendTo({ fn: 'demo::sound', args: { id: 'late', part: '$seq' } }).catch(failed('sendTo'))
      case 'start-alone':
        return void iii.mic.start().catch(failed('mic'))
    }
  })

  const talk = (opts?: Parameters<typeof iii.mic.start>[0]) =>
    iii.mic.start(opts).then((r) => {
      recording = r
      add(`rate ${r.rate}`)
      void r.done.then((d) => add(`${d.reason} ${d.seconds}${d.message ? ` (${d.message})` : ''}`))
    }, failed('mic'))
  const to = { fn: 'demo::sound', args: { id: 'd1', sound: { seq: '$seq', pcm16: '$pcm' }, end: ['$last'], n: 1 } }

  return (
    <ListDetail
      showDetail={detail()}
      list={
        <Page
          title="Edges"
          shortcuts={[
            { id: 'next', keys: 'j', label: 'Next' },
            { id: 'send', keys: 'mod+enter', label: 'Send' },
            { id: 'bad', keys: 'ctrl+j', label: 'Never' },
          ]}
          onShortcut={(id) => add(`list ${id}`)}
        >
          <Column>
            <Button testTag="hold" text="Hold" onPress={() => add('press')} onHold={(phase) => add(phase)} />
            <Button testTag="off" text="Off" enabled={false} onHold={(phase) => add(phase)} />
            <Image
              testTag="shot"
              file={{ fn: 'demo::file', payload: { path: 'cart.png' }, key: 'k1' }}
              zoom
              onPress={(x, y) => add(`at ${x} ${y}`)}
              onRegion={(...r) => add(`region ${r.join(' ')}`)}
              onError={(message) => add(message)}
            />
            <Image testTag="still" src="" onRegion={() => add('never')} />
            <RemoteScreen testTag="screen" wire={{}} zoom onRegion={(x, _y, w) => add(`screen ${x} ${w}`)} />
            <Scroll testTag="pictures" axis="horizontal" snap="center" onSelect={(i) => add(`picture ${i}`)}>
              <Text>before</Text>
              <Text>after</Text>
            </Scroll>
            <Scroll testTag="plain" onSelect={() => add('never')}>
              <Text>one</Text>
            </Scroll>
            <Markdown
              testTag="text"
              text={'Before ![cart](a.png) and ![other](b.png)'}
              images={{ 'a.png': { file: { fn: 'demo::file' } }, 'c.png': {} }}
              onOpen={(address) => add(`open ${address}`)}
            />
            <HtmlView testTag="report" label="Orders lost" html={REPORT} onLink={(href) => add(href)} />
            <HtmlView
              testTag="report-file"
              label="Orders lost"
              src={{ fn: 'demo::page' }}
              onLink={(href) => add(href)}
            />
            <Video
              testTag="video"
              label="Checkout"
              src={{ fn: 'demo::video' }}
              onTime={(at, playing) => add(`${at} ${playing}`)}
            />
            <DataGrid
              testTag="orders"
              source={orders}
              columns={[{ id: 'total', title: 'Total' }]}
              checked={checked()}
              onCheck={(keys) => setChecked(keys as string[])}
            />
            <DataGrid
              testTag="stubborn"
              source={orders}
              columns={[{ id: 'total', title: 'Total' }]}
              checked={['a', 'b']}
              onCheck={(keys) => add(`checked ${keys.join()}`)}
            />
            <Chart testTag="chart" kind="bar" series={[1, 2]} ahead={[3]} onSelect={(i) => add(`bar ${i}`)} />
            <Waveform testTag="mic-wave" source="mic" onSelect={() => add('never')} />
            <List
              testTag="list"
              source={pictures}
              templates={[
                (r) => (
                  <Image
                    src={r.src}
                    onPress={itemHandler((p: { id: string }, x: number, y: number) => add(`${p.id} at ${x} ${y}`))}
                  />
                ),
              ]}
            />
            <Button testTag="talk" text="Talk" onPress={() => void talk({ to })} />
            <Button testTag="talk-short" text="Talk" onPress={() => void talk({ to, seconds: 1.4, chunkMs: 5000 })} />
            <Button testTag="talk-later" text="Talk" onPress={() => void talk()} />
            <Button
              testTag="talk-out"
              text="Talk"
              onPress={() => void talk({ to: { fn: 'other::sound', args: {} } })}
            />
            <Button testTag="stop" text="Stop" onPress={() => void recording?.stop().then(() => add('stopped'))} />
            <Button
              testTag="chat"
              text="Ask"
              onPress={() => void iii.chat.start('Look at #482').then((opened) => add(`chat ${opened}`))}
            />
            <Button testTag="chat-empty" text="Ask" onPress={() => void iii.chat.start(' ').catch(failed('chat'))} />
            <Button
              testTag="chat-open"
              text="Open"
              onPress={() => void iii.chat.open('s7').then((opened) => add(`open ${opened}`), failed('open'))}
            />
            <Text testTag="log">{log().join(', ')}</Text>
            <Sheet open={sheet()}>
              <Text>over the page</Text>
            </Sheet>
          </Column>
        </Page>
      }
      detail={
        <Page
          title="Detail"
          shortcuts={[{ id: 'down', keys: 'j', label: 'Down' }]}
          onShortcut={(id) => add(`detail ${id}`)}
        />
      }
    />
  )
}

defineApp({
  catalog: 6,
  pages: { root: Root, order: () => <Text testTag="order">an order</Text> },
  widgets: {
    talk: defineWidget({
      title: 'Talk',
      icon: 'mic',
      sizes: ['M'],
      view: () => (
        <Widget>
          <Button testTag="widget-open" text="Open" onPress={() => void iii.nav.push('order', { id: 'a' })} />
          <Button
            testTag="widget-talk"
            text="Talk"
            onPress={() => void iii.mic.start({ to: { fn: 'demo::sound', args: {} } }).catch(failed('mic'))}
          />
        </Widget>
      ),
    }),
  },
})
