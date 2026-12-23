/** The person's keys for driving: which ones, and in what order. They stay on this device. */
import {
  Button,
  Chip,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  For,
  IconButton,
  iii,
  type JsonObject,
  List,
  ListRow,
  Page,
  Row,
  Text,
  TextField,
  untrack,
} from '@iii-dev/native-ui'
import { keys, setKeys } from '../device'
import { useWheel } from '../drive'
import { type Chord, chordOf, FIRST, faceOf, MOST, OFFERED, saidOf } from '../model/keys'
import { iHold, session } from '../store'
import { SIDE } from '../ui'

interface Item {
  chord: string
  title: string
  written: string
  [field: string]: string
}

export function KeysPage(props: { params: JsonObject }) {
  // Whoever chooses keys while they drive goes on driving: the page under this one asks for nothing.
  const of = () => session(String(props.params.session ?? ''))
  const driving = untrack(() => {
    const s = of()
    return !!s && iHold(s)
  })
  useWheel(of, () => driving)

  const [text, setText] = createSignal('')
  const list = createList<Item>({ key: 'chord' })
  createEffect(() =>
    list.set(keys().map((chord) => ({ chord, title: saidOf(chord), written: saidOf(chord) === chord ? '' : chord }))),
  )
  const others = createMemo(() => OFFERED.filter((chord) => !keys().includes(chord)))
  const full = () => keys().length >= MOST

  const add = () => {
    const chord = chordOf(text())
    if (!chord) return iii.ui.toast('Write it like ctrl+shift+t', 'error')
    setKeys([...keys(), chord])
    setText('')
  }
  const move = (chord: Chord, to: number) => {
    const rest = keys().filter((k) => k !== chord)
    rest.splice(to, 0, chord)
    setKeys(rest)
  }

  return (
    <Page
      title="Your keys"
      subtitle="Kept on this device"
      actions={
        <Button testTag="keys-reset" kind="ghost" small onPress={() => setKeys(FIRST)}>
          Reset
        </Button>
      }
      bottom={
        <Row gap={8} padding={[10, SIDE]} align="center">
          <TextField
            testTag="chord"
            a11yLabel="A key, or several joined with +"
            weight={1}
            mono
            autocorrect={false}
            placeholder="ctrl+shift+t"
            value={text()}
            enabled={!full()}
            onChange={setText}
            onSubmit={add}
          />
          <Button testTag="chord-add" kind="primary" enabled={!full() && text().trim() !== ''} onPress={add}>
            Add
          </Button>
        </Row>
      }
    >
      <List
        testTag="my-keys"
        weight={1}
        dividers
        source={list}
        dragGroup="keys"
        onDrop={(chord, to) => move(String(chord), to)}
        header={
          <Text role="small" tone="muted" padding={[12, SIDE, 8, SIDE]}>
            Hold one and drag it to move it. On a Mac, ctrl is cmd.
          </Text>
        }
        templates={[
          (row) => (
            <ListRow
              icon="grip-vertical"
              title={row.title}
              subtitle={row.written}
              subtitleMono
              trailing={
                <IconButton
                  testTag="key-remove"
                  icon="x"
                  label="Take it away"
                  onPress={(item: Item) => setKeys(keys().filter((k) => k !== item.chord))}
                />
              }
            />
          ),
        ]}
        footer={
          <Column gap={8} padding={[16, SIDE, 24, SIDE]} visible={others().length > 0 && !full()}>
            <Text role="smallStrong" tone="muted">
              MORE KEYS
            </Text>
            <Row wrap gap={8}>
              <For each={others()}>
                {(chord) => (
                  <Chip testTag="key-add" icon="plus" onPress={() => setKeys([...keys(), chord])}>
                    {faceOf(chord)}
                  </Chip>
                )}
              </For>
            </Row>
          </Column>
        }
      />
    </Page>
  )
}
