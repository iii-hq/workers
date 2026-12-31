/** A message field with a list of names under it, a look worked out by the script, and what came in a log. */
import {
  Button,
  Card,
  Column,
  createSignal,
  defineApp,
  type FieldKey,
  For,
  type LookRun,
  MessageField,
  type MessageText,
  type PickedFile,
  replaceRange,
  Show,
  Text,
  type TextRange,
} from '@iii-dev/native-ui'

const NAMES = ['Bia', 'Bianca', 'Caio']

/** What the script finds in a text: names, and bold with its signs. */
function lookOf(text: string): LookRun[] {
  const runs: LookRun[] = []
  for (const m of text.matchAll(/@(?:Bianca|Bia|Caio)\b/g)) {
    runs.push({ from: m.index, to: m.index + m[0].length, as: 'name' })
  }
  for (const m of text.matchAll(/\*\*(.+?)\*\*/g)) {
    const [from, to] = [m.index, m.index + m[0].length]
    runs.push({ from, to: from + 2, as: 'mark' }, { from: from + 2, to: to - 2, as: 'strong' })
    runs.push({ from: to - 2, to, as: 'mark' })
  }
  return runs
}

interface Params {
  start?: string
  /** No handler of its kind is given. */
  deaf?: boolean
  takes?: boolean | { accept?: string[]; max?: number; maxBytes?: number; preview?: boolean }
}

function Root({ params }: { params: unknown }) {
  const props = params as Params
  const [log, setLog] = createSignal<string[]>([])
  const say = (line: string) => setLog((all) => [...all, line])
  const [value, setValue] = createSignal<string | MessageText>(props.start ?? '')
  const [plain, setPlain] = createSignal(false)
  const [open, setOpen] = createSignal(true)
  const text = () => {
    const v = value()
    return typeof v === 'string' ? v : v.text
  }
  const [caret, setCaret] = createSignal<TextRange>([0, 0])
  /** The name that is being typed: where it is, and those that begin so. */
  const typed = () => {
    const found = /(^|\s)@(\w*)$/.exec(text().slice(0, caret()[1]))
    if (!found) return null
    const names = NAMES.filter((n) => n.toLowerCase().startsWith(found[2].toLowerCase()))
    return names.length ? { range: [caret()[1] - found[2].length - 1, caret()[1]] as const, names } : null
  }
  const [at, setAt] = createSignal(0)
  const choose = (name: string) => {
    const range = typed()?.range
    if (!range) return
    const next = replaceRange(text(), range, `@${name} `)
    setValue(next)
    // A write is not told back: the caret it puts is the script's to remember.
    setCaret(next.caret)
  }
  const key = (k: FieldKey) => {
    say(`key ${k}`)
    const names = typed()?.names ?? []
    if (k === 'arrowdown') setAt((i) => (i + 1) % names.length)
    else if (k === 'arrowup') setAt((i) => (i + names.length - 1) % names.length)
    else if (k === 'escape') setOpen(false)
    else choose(names[at()] ?? '')
  }
  const send = (what: string) => {
    say(`send ${JSON.stringify(what)}`)
    setValue('')
    setCaret([0, 0])
  }
  // One node, which goes away and comes back with what is in it.
  const field = (
    <MessageField
      testTag="field"
      value={value()}
      placeholder="Message"
      look={plain() ? null : lookOf(text())}
      keys={typed() ? ['arrowup', 'arrowdown', 'enter', 'tab', 'escape'] : null}
      takesFiles={props.takes ?? true}
      onChange={(t, c) => {
        setCaret(c)
        if (t !== text()) {
          say(`text ${JSON.stringify(t)} ${c.join('-')}`)
          setAt(0)
        } else {
          say(`caret ${c.join('-')}`)
        }
        setValue(t)
      }}
      {...(props.deaf
        ? {}
        : {
            onKey: key,
            onSubmit: send,
            onFiles: (files: PickedFile[], refused: unknown[]) => say(`files ${JSON.stringify({ files, refused })}`),
          })}
    />
  )
  return (
    <Column>
      <Show
        when={open()}
        fallback={
          <Button testTag="back" onPress={() => setOpen(true)}>
            Back
          </Button>
        }
      >
        <Card kind="raised">
          {field}
          <Button testTag="send" onPress={() => send(text())}>
            Send
          </Button>
          <Button testTag="plain" onPress={() => setPlain(true)}>
            Plain
          </Button>
          <Button testTag="fill" onPress={() => setValue({ text: 'one two', caret: [0, 3] })}>
            Fill
          </Button>
          <Button testTag="lines" onPress={() => setValue('one\r\ntwo\rthree')}>
            Lines
          </Button>
          <Button testTag="same" onPress={() => setValue({ text: text(), caret: [0, 0] })}>
            Same
          </Button>
        </Card>
      </Show>
      <For each={typed()?.names}>
        {(name, i) => <Text testTag={`name ${name}`}>{`${i() === at() ? '>' : ''}${name}`}</Text>}
      </For>
      <Text testTag="log">{log().join('\n')}</Text>
    </Column>
  )
}

defineApp({ catalog: 13, pages: { root: Root } })
