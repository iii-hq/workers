/**
 * Where a message is written. The host has the text and the caret; the script says how what it has seen looks, opens a
 * list of names at an @, and takes the arrow keys, Enter, Tab and Escape only while that list is open. Paste a file or
 * drop one on the card: the app sends it to the worker, and the script hears its name. The caret of a write is the
 * script's to keep: a write is never told back.
 */
import {
  Button,
  Card,
  Column,
  createSignal,
  defineApp,
  For,
  Icon,
  IconButton,
  iii,
  ListRow,
  type LookRun,
  MessageField,
  type MessageText,
  type NodeRef,
  Page,
  type PickedFile,
  Row,
  replaceRange,
  Show,
  Spacer,
  Text,
  type TextRange,
} from '@iii-dev/native-ui'

const NAMES = ['Ana Souza', 'Bia Ramos', 'Caio Lima', 'Dani Rocha']
const SIGNS = [
  { sign: '**', as: 'strong' },
  { sign: '_', as: 'em' },
  { sign: '~~', as: 'strike' },
  { sign: '`', as: 'code' },
] as const

/** How the words will look: a sign on both sides, faint, and a name after an @. */
function lookOf(text: string): LookRun[] {
  const runs: LookRun[] = []
  for (const m of text.matchAll(/(\*\*|~~|_|`)(\S(?:.*?\S)?)\1/g)) {
    const from = m.index + m[1].length
    const to = from + m[2].length
    const as = SIGNS.find((s) => s.sign === m[1])?.as ?? 'strong'
    runs.push({ from: m.index, to: from, as: 'mark' }, { from, to, as }, { from: to, to: to + m[1].length, as: 'mark' })
  }
  for (const name of NAMES) {
    for (let at = text.indexOf(`@${name}`); at >= 0; at = text.indexOf(`@${name}`, at + 1)) {
      runs.push({ from: at, to: at + name.length + 1, as: 'name' })
    }
  }
  return runs
}

function Root() {
  const [text, setText] = createSignal<string | MessageText>('')
  const [caret, setCaret] = createSignal<TextRange>([0, 0])
  const [picked, setPicked] = createSignal(0)
  const [closed, setClosed] = createSignal(false)
  const [files, setFiles] = createSignal<PickedFile[]>([])
  const [said, setSaid] = createSignal('')
  let field: NodeRef | undefined

  const words = () => {
    const now = text()
    return typeof now === 'string' ? now : now.text
  }
  /** What is written after an @ before the caret, and who it may be. */
  const asked = () => {
    const [from, to] = caret()
    const m = from === to ? /(?:^|\s)@(\w*)$/.exec(words().slice(0, to)) : null
    if (!m || closed()) return null
    const names = NAMES.filter((n) => n.toLowerCase().startsWith(m[1].toLowerCase()))
    return names.length ? { range: [to - m[1].length - 1, to] as TextRange, names } : null
  }
  const write = (next: { text: string; caret: TextRange }) => {
    setText(next)
    setCaret(next.caret)
  }
  const take = (name: string) => {
    const now = asked()
    if (now) write(replaceRange(words(), now.range, `@${name} `))
    setPicked(0)
  }
  const onKey = (key: string) => {
    const names = asked()?.names ?? []
    if (key === 'escape') setClosed(true)
    else if (key === 'arrowdown') setPicked((i) => (i + 1) % names.length)
    else if (key === 'arrowup') setPicked((i) => (i + names.length - 1) % names.length)
    else take(names[picked()])
  }
  /** Puts a sign at both sides of what is selected, or at the caret, and the caret between them. */
  const around = (sign: string) => {
    const [from, to] = caret()
    const next = replaceRange(words(), [from, to], sign + words().slice(from, to) + sign)
    write({ text: next.text, caret: [from + sign.length, to + sign.length] })
    if (field) iii.ui.focus(field)
  }
  const send = () => {
    if (!words().trim() && !files().length) return
    setSaid([words(), ...files().map((f) => f.name)].filter(Boolean).join('\n'))
    setFiles([])
    write({ text: '', caret: [0, 0] })
  }
  return (
    <Page title="Message to Launch">
      <Column weight={1} gap={8} padding={12} justify="end">
        <Show when={said()}>
          <Text selectable>{said()}</Text>
        </Show>
        <Show when={asked()}>
          {(open) => (
            <Card kind="raised" padding={[6, 0]}>
              <For each={open().names}>
                {(name, i) => (
                  <ListRow title={name} compact icon="user" selected={i() === picked()} onPress={() => take(name)} />
                )}
              </For>
            </Card>
          )}
        </Show>
        <Card kind="raised">
          <For each={files()}>
            {(file) => (
              <Row align="center" gap={8} padding={[12, 14, 0, 14]}>
                <Icon name="file-text" size={16} tone="muted" />
                <Text weight={1} role="small" maxLines={1} text={file.name} />
              </Row>
            )}
          </For>
          <MessageField
            ref={(node) => {
              field = node
            }}
            a11yLabel="Message to Launch"
            placeholder="Write, @ for a name"
            padding={[14, 18, 8, 18]}
            value={text()}
            look={lookOf(words())}
            keys={asked() ? ['arrowup', 'arrowdown', 'enter', 'tab', 'escape'] : null}
            takesFiles={{ max: 10 }}
            onChange={(next, at) => {
              setText(next)
              setCaret(at)
              setClosed(false)
              setPicked(0)
            }}
            onKey={onKey}
            onSubmit={send}
            onFiles={(came, refused) => {
              setFiles((all) => [...all, ...came])
              if (refused.length) iii.ui.toast(`${refused[0].name} can't be sent`, 'error')
            }}
          />
          <Row align="center" gap={4} padding={[2, 10, 10, 10]}>
            <For each={SIGNS}>
              {(s) => (
                <Button small kind="ghost" a11yLabel={s.as} onPress={() => around(s.sign)}>
                  {s.sign}
                </Button>
              )}
            </For>
            <Spacer weight={1} />
            <IconButton icon="arrow-up" label="Send" active onPress={send} />
          </Row>
        </Card>
      </Column>
    </Page>
  )
}

defineApp({ catalog: 13, pages: { root: Root } })
