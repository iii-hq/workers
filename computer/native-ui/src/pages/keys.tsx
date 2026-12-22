/** The person's keys: which ones, in what order. Kept on this device. */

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
  List,
  ListRow,
  Page,
  Row,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { chordOf, DEFAULT_KEYS, keyName, keys, SUGGESTED, setKeys } from '../keys'
import { Section } from './parts'

interface KeyItem {
  key: string
  title: string
  chord: string
  [field: string]: string
}

export function KeysPage() {
  const [text, setText] = createSignal('')
  const rows = createList<KeyItem>({ key: 'key' })
  createEffect(() => rows.set(keys().map((k) => ({ key: k, title: keyName(k), chord: keyName(k) === k ? '' : k }))))
  const more = createMemo(() => SUGGESTED.filter((k) => !keys().includes(k)))

  const add = () => {
    const chord = chordOf(text())
    if (!chord) {
      iii.ui.toast('Write it like ctrl+shift+t', 'error')
      return
    }
    setKeys([...keys(), chord])
    setText('')
  }
  const move = (key: string | number, index: number) => {
    const rest = keys().filter((k) => k !== key)
    rest.splice(index, 0, String(key))
    setKeys(rest)
  }

  return (
    <Page
      testTag="keys-page"
      title="Your keys"
      subtitle="Kept on this device"
      actions={
        <Button testTag="keys-reset" small kind="ghost" onPress={() => setKeys(DEFAULT_KEYS)}>
          Reset
        </Button>
      }
      bottom={
        <Row gap={8} padding={[10, 16]} align="center">
          <TextField
            testTag="chord"
            weight={1}
            placeholder="ctrl+shift+t"
            mono
            autocorrect={false}
            value={text()}
            onChange={setText}
            onSubmit={add}
          />
          <Button testTag="chord-add" kind="primary" enabled={text().trim() !== ''} onPress={add}>
            Add
          </Button>
        </Row>
      }
    >
      <List
        testTag="my-keys"
        weight={1}
        dividers
        source={rows}
        dragGroup="keys"
        onDrop={(key, index) => move(key, index)}
        header={
          <Text role="small" tone="muted" padding={[14, 16, 8, 16]}>
            Hold one and drag it to change the order.
          </Text>
        }
        templates={[
          (row) => (
            <ListRow
              title={row.title}
              subtitle={row.chord}
              subtitleMono
              icon="grip-vertical"
              trailing={
                <IconButton
                  testTag="key-remove"
                  icon="x"
                  label="Remove"
                  onPress={(item: KeyItem) => setKeys(keys().filter((k) => k !== item.key))}
                />
              }
            />
          ),
        ]}
        footer={
          <Column>
            <Section title="Add one" />
            <Row wrap gap={8} padding={[4, 16, 20, 16]}>
              <For each={more()}>
                {(k) => (
                  <Chip testTag="key-add" icon="plus" onPress={() => setKeys([...keys(), k])}>
                    {keyName(k)}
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
