/**
 * Catalogue 13, where a message is written: names are finished in the middle
 * of a sentence with the keys, what is written shows how it will look, files
 * are pasted, and Enter sends. The page keeps the text it was told.
 */
import {
  Card,
  Column,
  createSignal,
  defineApp,
  type FieldKey,
  For,
  IconButton,
  ListRow,
  type LookRun,
  Markdown,
  MessageField,
  type MessageText,
  Page,
  type PickedFile,
  Row,
  replaceRange,
  Text,
  type TextRange,
} from '@iii-dev/native-ui'

const PEOPLE = ['Bia', 'Bianca', 'Caio']

/** The look of a text: names, and what stands between two signs with its signs. */
function lookOf(text: string): LookRun[] {
  const runs: LookRun[] = []
  for (const m of text.matchAll(/@(?:Bianca|Bia|Caio)\b/g)) {
    runs.push({ from: m.index, to: m.index + m[0].length, as: 'name' })
  }
  for (const [sign, as] of [
    ['**', 'strong'],
    ['`', 'code'],
  ] as const) {
    for (let from = text.indexOf(sign); from >= 0; ) {
      const to = text.indexOf(sign, from + sign.length)
      if (to < 0) break
      const end = to + sign.length
      runs.push({ from, to: from + sign.length, as: 'mark' }, { from: from + sign.length, to, as })
      runs.push({ from: to, to: end, as: 'mark' })
      from = text.indexOf(sign, end)
    }
  }
  return runs
}

function Root() {
  const [value, setValue] = createSignal<string | MessageText>('')
  const [caret, setCaret] = createSignal<TextRange>([0, 0])
  const [at, setAt] = createSignal(0)
  const [files, setFiles] = createSignal<PickedFile[]>([])
  const [sent, setSent] = createSignal<string[]>([])
  const text = () => {
    const v = value()
    return typeof v === 'string' ? v : v.text
  }
  /** The name that is being typed before the caret: where it stands, and who it may be. */
  const typed = () => {
    const [from, to] = caret()
    const found = from === to && /(?:^|\s)(@\w*)$/.exec(text().slice(0, to))
    if (!found) return null
    const people = PEOPLE.filter((p) => p.toLowerCase().startsWith(found[1].slice(1).toLowerCase()))
    return people.length ? { range: [to - found[1].length, to] as const, people } : null
  }
  const write = (next: MessageText & { caret: TextRange }) => {
    setValue(next)
    setCaret(next.caret)
    setAt(0)
  }
  const choose = (name: string | undefined) => {
    const range = typed()?.range
    if (range && name) write(replaceRange(text(), range, `@${name}`))
  }
  const key = (k: FieldKey) => {
    const people = typed()?.people ?? []
    if (k === 'arrowdown') setAt((i) => (i + 1) % people.length)
    else if (k === 'arrowup') setAt((i) => (i + people.length - 1) % people.length)
    else if (k === 'escape') setCaret([-1, -1])
    else choose(people[at()])
  }
  // A draft that comes late: the person writes already, and may be composing a word.
  setTimeout(() => setValue('a draft'), 5000)
  const send = () => {
    setSent((all) => [...all, [text(), ...files().map((f) => f.name)].join(' + ')])
    setFiles([])
    write({ text: '', caret: [0, 0] })
  }
  return (
    <Page title="General" onPress={() => {}}>
      <Column>
        <For each={sent()}>{(said) => <Markdown text={said} size={15} names="person:" />}</For>
        <For each={typed()?.people}>
          {(name, i) => (
            <ListRow title={name} compact titleWeight="medium" selected={i() === at()} onPress={() => choose(name)} />
          )}
        </For>
        <Card kind="raised">
          <MessageField
            testTag="field"
            a11yLabel="Message to General"
            value={value()}
            placeholder="Message to General"
            look={lookOf(text())}
            keys={typed() ? ['arrowup', 'arrowdown', 'enter', 'tab', 'escape'] : null}
            takesFiles={{ max: 10, preview: true }}
            padding={[14, 18, 8, 18]}
            onChange={(said, where) => {
              setValue(said)
              setCaret(where)
              setAt(0)
            }}
            onKey={key}
            onSubmit={send}
            onFiles={(came, refused) =>
              setFiles((all) => [...all, ...came, ...refused.map((r) => ({ name: r.why }) as PickedFile)])
            }
          />
          <Row>
            <For each={files()}>{(f) => <Text fontWeight="medium">{f.name}</Text>}</For>
            <IconButton testTag="send" icon="arrow-up" label="Send" onPress={send} />
          </Row>
        </Card>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 13, pages: { root: Root } })
