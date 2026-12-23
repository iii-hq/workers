/** What starts a recording, and what doesn't (catalogue 6, `micStart`): every handler here asks for one. */
import {
  Button,
  Column,
  createList,
  createSignal,
  Dial,
  defineApp,
  defineWidget,
  type IiiError,
  iii,
  Lanes,
  List,
  ListRow,
  Markdown,
  onMount,
  Page,
  Scroll,
  Segmented,
  Slider,
  Switch,
  Text,
  TextField,
  TimePicker,
  usePage,
  ValueView,
  Widget,
} from '../../src/index'

const [log, setLog] = createSignal<string[]>([])
const add = (line: string) => setLog((l) => [...l, line])
const record = (what: string) =>
  void iii.mic.start({ to: { fn: 'demo::sound', args: {} } }).then(
    (r) => void r.done.then((d) => add(`${what} ${d.reason}`)),
    (err: IiiError) => add(`${what} ${err.code}`),
  )
/** A button that goes from under the finger: the SDK tells its hold's end, not the host. */
const [there, setThere] = createSignal(true)
const went = (what: string, asked: Promise<unknown>) =>
  void asked.then(
    () => add(`${what} went`),
    (err: IiiError) => add(`${what} ${err.code}`),
  )

function Root() {
  const page = usePage()
  const rows = createList({ key: 'id', items: [{ id: 'a' }, { id: 'b' }] })
  iii.on('demo::again', {}, () => record('again'))
  iii.on('demo::hide', {}, () => setThere(false))
  return (
    <Page title="Touches" shortcuts={[{ id: 'talk', keys: 't', label: 'Talk' }]} onShortcut={() => record('shortcut')}>
      <Column>
        <Button testTag="nothing" text="Nothing" onPress={() => {}} onLongPress={() => {}} />
        <Button testTag="press" text="Talk" onPress={() => record('press')} onLongPress={() => record('long')} />
        <Button testTag="hold" text="Hold" onHold={(phase) => record(phase)} />
        <Button
          testTag="let-go"
          text="Hold"
          onHold={(phase) => phase !== 'start' && phase !== 'out' && record(phase)}
        />
        <Button testTag="hides" text="Hold" visible={there()} onHold={(phase) => phase !== 'start' && record(phase)} />
        <TextField testTag="field" value="" onChange={() => record('typed')} onSubmit={() => record('submit')} />
        <Slider testTag="slider" value={1} max={9} onChange={() => record('slid')} onCommit={() => record('slider')} />
        <Dial testTag="dial" value={0} onChange={() => record('turned')} onCommit={() => record('dial')} />
        <TimePicker testTag="time" value="09:00" onChange={() => record('time')} />
        <Switch testTag="switch" checked={false} onChange={() => record('switch')} />
        <Segmented testTag="options" options={['a', 'b']} selected={0} onSelect={() => record('option')} />
        <Lanes testTag="lanes" titles={['a', 'b']} selected={0} onSelect={() => record('lane')}>
          <Text>a</Text>
          <Text>b</Text>
        </Lanes>
        <Scroll testTag="scroll" axis="horizontal" snap="start" onSelect={() => record('scroll')}>
          <Text>one</Text>
          <Text>two</Text>
        </Scroll>
        <ValueView testTag="value" value={{ on: false }} editable onEdit={() => record('edit')} />
        <Markdown testTag="text" text="[a](https://acme.test)" onLink={() => record('link')} />
        <List
          testTag="rows"
          source={rows}
          templates={[(row) => <ListRow testTag="row" title={row.id} onPress={() => record('row')} />]}
          dragGroup="rows"
          onDrop={() => record('drop')}
        />
        <Button
          testTag="twice"
          text="Twice"
          onPress={() => {
            record('first')
            record('second')
          }}
        />
        <Button
          testTag="stop"
          text="Again"
          onPress={async () => {
            const r = await iii.mic.start({ seconds: 1, to: { fn: 'demo::sound', args: {} } })
            await r.done
            record('after')
          }}
        />
        <Button
          testTag="yes"
          text="Ask"
          onPress={async () => (await iii.ui.confirm({ title: 'Talk?', confirm: 'Talk' })) && record('yes')}
        />
        <Button
          testTag="no"
          text="Ask"
          onPress={async () => (await iii.ui.confirm({ title: 'Talk?', confirm: 'Talk' })) || record('no')}
        />
        <Button
          testTag="menu"
          text="More"
          onPress={async () => {
            const i = await iii.ui.actionMenu(null, { actions: [{ label: 'Talk' }] })
            record(i < 0 ? 'none' : 'item')
          }}
        />
        <Button
          testTag="name"
          text="Name"
          onPress={async () => {
            await iii.ui.prompt({ title: 'Name', confirm: 'Save' })
            record('name')
          }}
        />
        <Button
          testTag="toast"
          text="Toast"
          onPress={async () => record((await iii.ui.toast('Saved', { action: 'Talk' })) ? 'button' : 'gone')}
        />
        <Button testTag="push" text="Open" onPress={() => void iii.nav.push('talk')} />
        <Button testTag="replace" text="Open" onPress={() => void page.replace('talk')} />
        <Text testTag="log">{log().join(', ')}</Text>
      </Column>
    </Page>
  )
}

function Talk() {
  const page = usePage()
  onMount(() => record('mount'))
  return (
    <Page title="Talk">
      <Button testTag="back" text="Done" onPress={() => page.pop()} />
      <Text testTag="talk-log">{log().join(', ')}</Text>
    </Page>
  )
}

defineApp({
  catalog: 6,
  pages: { root: Root, talk: Talk },
  widgets: {
    ask: defineWidget({
      title: 'Ask',
      icon: 'mic',
      sizes: ['M'],
      view: () => (
        <Widget>
          <Button
            testTag="w-hold"
            text="Hold"
            onHold={(phase) => phase !== 'start' && went(phase, iii.chat.start(phase))}
          />
          <Button
            testTag="w-hides"
            text="Hold"
            visible={there()}
            onHold={(phase) => {
              if (phase === 'start') return setThere(false)
              record('w')
              went(phase, iii.chat.start(phase))
            }}
          />
          <Button
            testTag="w-toast"
            text="Toast"
            onPress={async () => {
              await iii.ui.toast('Saved', { action: 'Ask' })
              went('toast', iii.chat.start('toast'))
            }}
          />
          <Button
            testTag="w-both"
            text="Both"
            onPress={() => {
              record('w')
              went('both', iii.chat.start('both'))
            }}
          />
          <Button testTag="w-open" text="Open" onPress={() => void iii.nav.push('talk')} />
          <Scroll testTag="w-scroll" onRefresh={() => went('refresh', iii.nav.push('talk'))}>
            <Text testTag="w-log">{log().join(', ')}</Text>
          </Scroll>
        </Widget>
      ),
    }),
  },
})
