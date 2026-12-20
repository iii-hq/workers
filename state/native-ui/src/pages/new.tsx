/** A new key. It is written only when there is none by that name: it never replaces a value. */

import {
  Button,
  Chip,
  Column,
  createMemo,
  createSignal,
  For,
  iii,
  Page,
  Scroll,
  Segmented,
  Show,
  StatusPanel,
  Text,
  TextField,
  usePage,
} from '@iii-dev/native-ui'
import { writeNew } from '../editor'
import { groupScopes } from '../families'
import { hasUnsafeNumber, type Json } from '../json'
import { scopes, useLive } from '../live'

const KINDS = ['Text', 'Number', 'Yes or no', 'JSON']
const [TEXT, NUMBER, TOGGLE] = [0, 1, 2]

/** What was typed as a value of that kind, or why it is not one. */
export function typed(kind: number, text: string, yes: boolean): { value: Json } | { why: string } {
  if (kind === TOGGLE) return { value: yes }
  if (kind === TEXT) return { value: text }
  if (!text.trim()) return { why: '' }
  if (kind === NUMBER) {
    const value = Number(text.trim().replace(/^(-?\d+),(\d+)$/, '$1.$2'))
    if (!Number.isFinite(value)) return { why: 'Not a number' }
    return hasUnsafeNumber(value) ? { why: 'Too large to hold exactly' } : { value }
  }
  try {
    const value = JSON.parse(text) as Json
    return hasUnsafeNumber(value) ? { why: 'A number in it is too large to hold exactly' } : { value }
  } catch (err) {
    return { why: `Not JSON yet: ${err instanceof Error ? err.message : 'it cannot be read'}` }
  }
}

/** A name nobody meant to write: the keyboard left a space. */
const nameProblem = (name: string) => (name !== name.trim() ? 'It begins or ends with a space' : undefined)

export function NewPage() {
  useLive()
  const page = usePage()
  const asked = page.params.scope
  const [scope, setScope] = createSignal(typeof asked === 'string' ? asked : '')
  const [key, setKey] = createSignal('')
  const [kind, setKind] = createSignal(TEXT)
  const [text, setText] = createSignal('')
  const [yes, setYes] = createSignal(false)
  const [problem, setProblem] = createSignal<string | null>(null)
  const [busy, setBusy] = createSignal(false)
  // A person's own scopes: a machine's families are not where a key is added by hand.
  const suggested = createMemo(() =>
    groupScopes(scopes() ?? [])
      .flatMap((group) => (group.kind === 'scope' && group.name ? [group.name] : []))
      .filter((name) => name !== scope() && name.toLowerCase().includes(scope().trim().toLowerCase()))
      .slice(0, 8),
  )
  const value = createMemo(() => typed(kind(), text(), yes()))
  const why = () => {
    const now = value()
    return 'why' in now && now.why ? now.why : undefined
  }
  const ready = () =>
    iii.env.online &&
    scope() !== '' &&
    key() !== '' &&
    !nameProblem(scope()) &&
    !nameProblem(key()) &&
    'value' in value()
  const create = async () => {
    const now = value()
    if (!ready() || busy() || !('value' in now)) return
    setBusy(true)
    setProblem(null)
    try {
      const refused = await writeNew(scope(), key(), now.value)
      if (refused) setProblem(refused)
      else page.replace('key', { scope: scope(), key: key() })
    } finally {
      setBusy(false)
    }
  }
  return (
    <Page
      title="New key"
      bottom={
        <Column padding={16}>
          <Button testTag="create" kind="primary" enabled={ready()} loading={busy()} onPress={() => void create()}>
            Create
          </Button>
        </Column>
      }
    >
      <Scroll weight={1}>
        <Column gap={16} padding={16}>
          <Show when={problem()}>
            {(line) => <StatusPanel testTag="problem" variant="alert" headline="Nothing was written" detail={line()} />}
          </Show>
          <TextField
            testTag="new-scope"
            label="Scope"
            placeholder="orders"
            value={scope()}
            error={nameProblem(scope())}
            mono
            autocorrect={false}
            autofocus={scope() === ''}
            onChange={setScope}
          />
          <Show when={suggested().length}>
            <Scroll axis="horizontal" gap={8}>
              <For each={suggested()}>
                {(name) => (
                  <Chip testTag="new-suggested" onPress={() => setScope(name)}>
                    {name}
                  </Chip>
                )}
              </For>
            </Scroll>
          </Show>
          <TextField
            testTag="new-key"
            label="Key"
            placeholder="4823"
            value={key()}
            error={nameProblem(key())}
            mono
            autocorrect={false}
            onChange={setKey}
          />
          <Column gap={8}>
            <Text role="small" tone="muted">
              Value
            </Text>
            <Segmented testTag="new-kind" options={KINDS} selected={kind()} onSelect={setKind} />
            <Show
              when={kind() !== TOGGLE}
              fallback={
                <Segmented
                  testTag="new-yes"
                  options={['No', 'Yes']}
                  selected={yes() ? 1 : 0}
                  onSelect={(i) => setYes(i === 1)}
                />
              }
            >
              <TextField
                testTag="new-value"
                value={text()}
                mono={kind() !== TEXT}
                lines={kind() === NUMBER ? 1 : 4}
                keyboard={kind() === NUMBER ? 'number' : 'text'}
                autocorrect={kind() === TEXT}
                error={why()}
                onChange={setText}
              />
            </Show>
          </Column>
        </Column>
      </Scroll>
    </Page>
  )
}
