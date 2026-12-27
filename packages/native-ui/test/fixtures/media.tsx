/** Catalogue 6's edges: what the SDK and the test host do around pictures, holds, keys, boxes, the Chat and the microphone. */
import {
  Button,
  Chart,
  Column,
  createList,
  createMemo,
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
  type PictureRegion,
  RemoteScreen,
  regionAround,
  Scroll,
  Sheet,
  Show,
  Switch as SwitchToggle,
  Text,
  TextField,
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
/** A picture in the script's hands. */
const DOT = 'data:image/png;base64,iVBORw0KGgo='
const REPORT =
  '<h1>Orders lost</h1><a href="https://acme.test/orders?day=1&amp;all=1">all</a> <a href="#total">total</a>'

function Root() {
  const orders = createList<Order>({ key: 'id', items: ORDERS })
  const pictures = createList({ key: 'id', items: ['p1', 'none'].map((id) => ({ id, src: id === 'p1' ? DOT : '' })) })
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
    <Page
      title="Edges"
      shortcuts={[
        { id: 'next', keys: 'j', label: 'Next' },
        { id: 'send', keys: 'mod+enter', label: 'Send' },
        { id: 'bad', keys: 'ctrl+j', label: 'Never' },
      ]}
      onShortcut={(id) => add(`list ${id}`)}
    >
      <ListDetail
        showDetail={detail()}
        list={
          <Column>
            <Button testTag="hold" text="Hold" onPress={() => add('press')} onHold={(phase) => add(phase)} />
            <Button
              testTag="off"
              text="Off"
              enabled={false}
              onHold={(phase) => add(phase)}
              onPress={() => add('off press')}
              onLongPress={() => add('off long press')}
            />
            <SwitchToggle testTag="off-switch" checked={false} enabled={false} onChange={() => add('never')} />
            <TextField
              testTag="off-field"
              enabled={false}
              onChange={() => add('never')}
              onSubmit={() => add('never')}
            />
            <Image
              testTag="shot"
              file={{ fn: 'demo::file', payload: { path: 'cart.png' }, key: 'k1' }}
              zoom
              onPress={(x, y) => add(`at ${x} ${y}`)}
              onRegion={(...r) => add(`region ${r.join(' ')}`)}
              onError={(message) => add(message)}
            />
            <Image testTag="still" src={DOT} onRegion={() => add('never')} />
            <Image testTag="empty" zoom onPress={() => add('never')} onRegion={() => add('never')} />
            <Image testTag="address" src="https://acme.test/a.png" onPress={() => add('never')} />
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
              images={{
                'a.png': { file: { fn: 'demo::file' } },
                'b.png': { file: { fn: 'other::file' } },
                'c.png': {},
              }}
              onOpen={(address) => add(`open ${address}`)}
            />
            <HtmlView testTag="report" label="Orders lost" html={REPORT} onLink={(href) => add(href)} />
            <HtmlView
              testTag="report-file"
              label="Orders lost"
              src={{ fn: 'demo::page' }}
              onLink={(href) => add(href)}
            />
            <HtmlView testTag="no-page" label="Not yet" onLink={() => add('never')} />
            <Video testTag="no-video" label="Not yet" onTime={() => add('never')} />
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
              testTag="chat-keys"
              text="Ask"
              onPress={() => void iii.chat.start('\u0000\u001b\u009b\ufffc').catch(failed('keys'))}
            />
            <Button
              testTag="chat-open"
              text="Open"
              onPress={() => void iii.chat.open('s7').then((opened) => add(`open ${opened}`), failed('open'))}
            />
            <Text testTag="log">{log().join(', ')}</Text>
            <Button
              testTag="menu"
              text="Menu"
              onPress={() => void iii.ui.confirm({ title: 'Sure?', confirm: 'Yes' })}
            />
            <Sheet open={sheet()}>
              <Text>over the page</Text>
            </Sheet>
          </Column>
        }
        detail={
          <Page
            title="Detail"
            shortcuts={[{ id: 'down', keys: 'j', label: 'Down' }]}
            onShortcut={(id) => add(`detail ${id}`)}
          />
        }
      />
    </Page>
  )
}

const NEAR: PictureRegion = [0.25, 0.25, 0.25, 0.25]

/** What the script asks to see while the person moves the same picture or recording: `data` is what a poll replaces. */
function Places() {
  const [region, setRegion] = createSignal<PictureRegion | null>(null, { equals: false })
  const [at, setAt] = createSignal<number | null>(null, { equals: false })
  const [data, setData] = createSignal({ x: 0.5, region: [...NEAR] as PictureRegion, at: 3 })
  const poll = () => setData((d) => ({ ...d, region: [...d.region] as PictureRegion }))
  const made = createMemo(() => regionAround(data().x, 0.5, 0.25))
  const file = { fn: 'demo::file' }
  iii.on('demo::on-place', {}, (step) => {
    if (step === 'poll') poll()
    else if (step === 'move') setData((d) => ({ ...d, x: 0.25 }))
    else if (typeof step === 'number') setAt(step)
    else setRegion(step === 'near' ? NEAR : null)
  })
  return (
    <Column>
      <Image testTag="held" file={file} zoom region={region()} onRegion={() => {}} />
      <Image testTag="unheard" file={file} zoom region={region()} />
      <Image testTag="back" file={file} zoom region={region()} onRegion={() => setRegion(NEAR)} />
      <RemoteScreen testTag="screen" wire={{}} zoom region={region()} onRegion={() => {}} />
      <Image testTag="literal" file={file} zoom region={regionAround(data().x, 0.5, 0.25)} onRegion={poll} />
      <Image testTag="picked" file={file} zoom region={data().region} onRegion={poll} />
      <Image testTag="made" file={file} zoom region={made()} onRegion={poll} />
      <Video testTag="clip" label="Checkout" src={file} at={at()} onTime={() => {}} />
      <Video testTag="polled" label="Checkout" src={file} at={data().at} onTime={poll} />
    </Column>
  )
}

/** Buttons that go, hide or stop listening, while they are held. */
function Holds() {
  const [there, setThere] = createSignal(true)
  const [listens, setListens] = createSignal(true)
  const [shown, setShown] = createSignal(true)
  const [extra, setExtra] = createSignal(true)
  const rows = createList({ key: 'id', items: [{ id: 'a' }, { id: 'b' }] })
  const kinds = createList({
    key: 'id',
    kind: 'kind',
    items: ['x', 'y', 'off'].map((id) => ({
      id,
      kind: 0,
      shown: true,
      on: id !== 'off',
      text: '[runs](https://a.test)',
    })),
  })
  iii.on('demo::on-hold', {}, (step) => {
    if (step === 'go') setThere(false)
    if (step === 'deaf') setListens(false)
    if (step === 'listen') setListens(true)
    if (step === 'only-b') rows.set([{ id: 'b' }])
    if (step === 'hide') setShown(false)
    if (step === 'show') setShown(true)
    if (step === 'x-kind') kinds.update('x', { kind: 1 })
    if (step === 'x-hide') kinds.update('x', { shown: false })
    if (step === 'x-text') kinds.update('x', { text: 'still x' })
  })
  const held = (kind: string) =>
    itemHandler((r: { id: string; kind: number }, phase: string) => add(`${r.id}${r.kind} ${kind} ${phase}`))
  return (
    <Column>
      <Show when={there()}>
        <Button
          testTag="goes"
          text="Goes"
          onHold={(phase) => {
            add(`goes ${phase}`)
            if (phase === 'cancel') setExtra(false)
          }}
        />
      </Show>
      <Show when={extra()}>
        <Text testTag="extra">held</Text>
      </Show>
      <Button testTag="stops" text="Stops" onHold={listens() ? (phase) => add(`stops ${phase}`) : undefined} />
      <Column visible={shown()}>
        <Button testTag="hides" text="Hides" onHold={(phase) => add(`hides ${phase}`)} onPress={() => add('hides')} />
      </Column>
      <List
        testTag="rows"
        source={rows}
        templates={[
          () => (
            <Button text="Row" onHold={itemHandler((r: { id: string }, phase: string) => add(`${r.id} ${phase}`))} />
          ),
        ]}
      />
      <List
        testTag="kinds"
        source={kinds}
        templates={[
          (r) => (
            <Column visible={r.shown}>
              <Button testTag="first" text="Row" enabled={r.on} onHold={held('first')} />
              <Markdown
                testTag="words"
                text={r.text}
                onLink={itemHandler((row: { id: string }, href: string) => add(`${row.id} ${href}`))}
              />
              <Image testTag="picture" src={DOT} zoom onRegion={() => add('never')} />
              <Video testTag="film" label="Checkout" src={{ fn: 'demo::video' }} onTime={() => add('never')} />
              <HtmlView testTag="sheet" label="Orders lost" html={REPORT} onLink={() => add('never')} />
            </Column>
          ),
          () => <Button testTag="second" text="Row" onHold={held('second')} />,
        ]}
      />
      <Text testTag="holds">{log().join(', ')}</Text>
    </Column>
  )
}

/** A Page where it is no page. */
function Wrong() {
  return (
    <ListDetail
      list={<Page title="List" shortcuts={[{ id: 'k', keys: 'k', label: 'K' }]} onShortcut={() => add('never')} />}
    />
  )
}

defineApp({
  catalog: 6,
  pages: { root: Root, places: Places, holds: Holds, wrong: Wrong, order: () => <Text testTag="order">an order</Text> },
  widgets: {
    talk: defineWidget({
      title: 'Talk',
      icon: 'mic',
      sizes: ['M'],
      view: () => {
        const asked = (what: string, answer: Promise<unknown>) => answer.then(() => add(`${what} went`), failed(what))
        iii.on('demo::on-widget', {}, () => {
          void asked('start', iii.chat.start('Look at #482'))
          void asked('open', iii.chat.open('s7'))
          void asked('push', iii.nav.push('order', { id: 'a' }))
        })
        return (
          <Widget>
            <Text testTag="widget-log">{log().join(', ')}</Text>
            <Image testTag="widget-shot" file={{ fn: 'demo::file' }} zoom onRegion={() => add('never')} />
            <Video testTag="widget-video" label="Checkout" src={{ fn: 'demo::video' }} onTime={() => add('never')} />
            <HtmlView testTag="widget-page" label="Orders lost" html={REPORT} onLink={() => add('never')} />
            <Scroll testTag="widget-scroll" axis="horizontal" snap="start" onSelect={() => add('never')}>
              <Text>one</Text>
            </Scroll>
            <Button testTag="widget-nothing" text="Nothing" onPress={() => {}} />
            <Button testTag="widget-open" text="Open" onPress={() => void iii.nav.push('order', { id: 'a' })} />
            <Button
              testTag="widget-talk"
              text="Talk"
              onPress={() => void iii.mic.start({ to: { fn: 'demo::sound', args: {} } }).catch(failed('mic'))}
            />
          </Widget>
        )
      },
    }),
  },
})
