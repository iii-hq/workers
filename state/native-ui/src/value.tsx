/** A key's value on a page or in a panel: read by its types, edited in place, saved with a look at what changes. */

import {
  Button,
  CodeView,
  Column,
  createMemo,
  createSignal,
  Diff,
  Divider,
  For,
  iii,
  ListRow,
  type NodeRef,
  Row,
  Segmented,
  Sheet,
  Show,
  StatusDot,
  StatusPanel,
  Text,
  TextField,
  Timestamp,
  ValueView,
} from '@iii-dev/native-ui'
import { readable, state } from './api'
import { isPinned, togglePin } from './device'
import { inTurn } from './doubts'
import type { Editor } from './editor'
import { jsonText, writeNew } from './editor'
import { count, plural, sizeText } from './format'
import { hasUnsafeNumber, type Json, pathText } from './json'
import { arranged, hintsFor, type Neighbours } from './kinds'
import { pages } from './live'
import { go } from './nav'
import { writeLine } from './rows'
import { Failed, Loading, Nothing } from './ui'
import { MAX_FIELDS } from './values'
import { useWatchers } from './watchers'

export const FIELDS = 0
export const JSON_TEXT = 1

/** The value, in one of its two forms; what to show when there is none. */
export function ValueBody(props: { editor: Editor; neighbours: Neighbours; as: number; editable: boolean }) {
  const ed = props.editor
  const held = () => ed.held()
  const hints = createMemo(() => {
    const value = ed.draft()
    return value === undefined || ed.wide() ? [] : hintsFor(value, props.neighbours, ed.key)
  })
  // The order of the fields is the first one the neighbours gave: rows don't move under the person later.
  const taught = createMemo<Neighbours>((was) => (was.size ? was : props.neighbours), props.neighbours)
  const inOrder = (value: Json | undefined) => (value === undefined || ed.wide() ? value : arranged(value, taught()))
  const draft = createMemo(() => inOrder(ed.draft()))
  const base = createMemo(() => (ed.dirty() ? inOrder(ed.base()) : undefined))
  const rounded = createMemo(() => hasUnsafeNumber(ed.draft()))
  const unread = () => ed.textError() !== null
  return (
    <Show
      when={
        ed.draft() !== undefined && (held().status === 'ready' || held().status === 'loading' || ed.dirty() || unread())
      }
      fallback={<Missing editor={ed} />}
    >
      <Show when={rounded() && props.as === JSON_TEXT}>
        <Text testTag="rounded" role="small" tone="warning" padding={[0, 0, 8, 0]}>
          A number here is too large for this app to hold exactly, and is shown rounded. The JSON cannot be edited.
        </Text>
      </Show>
      <Show when={ed.wide()}>
        <Text testTag="wide" role="small" tone="warning" padding={[0, 0, 8, 0]}>
          {`It has too many fields to be edited here, more than ${count(MAX_FIELDS)}. This is its JSON, to read.`}
        </Text>
      </Show>
      <Show
        when={props.as === JSON_TEXT || ed.wide()}
        fallback={
          <>
            <Show when={unread()}>
              <Text testTag="unread" role="small" tone="warning" padding={[0, 0, 8, 0]}>
                The JSON you are writing cannot be saved as it is, and is not here yet.
              </Text>
            </Show>
            <ValueView
              testTag="value"
              value={draft()}
              base={base()}
              // Its text would be written over.
              editable={props.editable && !unread()}
              hints={hints()}
              onEdit={ed.edit}
            />
          </>
        }
      >
        <Show
          when={props.editable && ed.textEditable() && !ed.wide()}
          fallback={
            <CodeView testTag="json" language="json" wrap selectable>
              {ed.text()}
            </CodeView>
          }
        >
          <TextField
            testTag="json-edit"
            value={ed.text()}
            mono
            lines={12}
            autocorrect={false}
            error={ed.textError() ?? undefined}
            onChange={ed.type}
          />
        </Show>
      </Show>
    </Show>
  )
}

function Missing(props: { editor: Editor }) {
  const held = () => props.editor.held()
  const why = () => {
    const now = held()
    return now.status === 'failed' ? now.why : null
  }
  const size = () => {
    const now = held()
    return now.status === 'large' ? now.size : null
  }
  return (
    <Show when={held().status !== 'loading'} fallback={<Loading />}>
      <Show
        when={why() === null}
        fallback={<Failed what="It could not be read" why={why() ?? ''} retry={() => props.editor.value.reload()} />}
      >
        <Show
          when={size()}
          fallback={<Nothing icon="trash-2" title="It is not there" description="It was deleted, or never written." />}
        >
          {(size) => (
            <Nothing
              icon="file"
              title="Too large to show here"
              description={`It ${'fields' in size() ? 'has' : 'is'} ${sizeText(size())}. Read it with state::get.`}
            />
          )}
        </Show>
      </Show>
    </Show>
  )
}

/** Places a notice shows with what they were and are; the rest is a count. */
const MAX_OVER = 10

/** What the person has to know: a write by somebody else, a save that did not land. */
export function Notices(props: { editor: Editor }) {
  const ed = props.editor
  return (
    <Show when={ed.notice()}>
      {(notice) => (
        <Column gap={8}>
          <StatusPanel
            testTag="notice"
            variant={notice().tone}
            headline={notice().headline}
            detail={notice().detail}
            action={
              <>
                <Show when={ed.held().status === 'gone' && ed.dirty()}>
                  <Button testTag="restore" small onPress={() => void ed.restore()}>
                    Write it again
                  </Button>
                </Show>
                <Show when={notice().revived}>
                  <Row gap={8}>
                    <Show when={ed.dirty()}>
                      <Button
                        testTag="write-whole"
                        small
                        enabled={!ed.saving() && ed.textError() === null}
                        onPress={() => void ed.save()}
                      >
                        Write it whole
                      </Button>
                    </Show>
                    <Button
                      testTag="remove"
                      small
                      kind="outline"
                      enabled={!ed.saving()}
                      onPress={() => void removeKey(ed)}
                    >
                      Remove it
                    </Button>
                  </Row>
                </Show>
              </>
            }
          />
          <For each={notice().over?.slice(0, MAX_OVER)}>
            {(c) => (
              <Column gap={2}>
                <Text role="code">{pathText(c.path) || 'The value'}</Text>
                <Diff testTag="over" kind="block" before={c.before} after={c.after} />
              </Column>
            )}
          </For>
          <Show when={(notice().over?.length ?? 0) > MAX_OVER}>
            <Text testTag="more-over" role="small" tone="muted">
              {`And ${plural((notice().over?.length ?? 0) - MAX_OVER, 'more place')}`}
            </Text>
          </Show>
        </Column>
      )}
    </Show>
  )
}

/** `2 changes`, the diff, and what to do with them. */
/** Below this many dp the count goes above the buttons, not beside them. */
const BAR_ROW = 320

/** `width`: the bar's, in dp, when it is known; 0 or none: the page's. */
export function SaveBar(props: { editor: Editor; width?: number }) {
  const ed = props.editor
  const narrow = () => {
    const width = props.width || iii.env.width
    return width > 0 && width < BAR_ROW
  }
  const [looking, setLooking] = createSignal(false)
  /** The key may be open on the page under this one too: the question shows where Save was pressed. */
  const [asked, setAsked] = createSignal(false)
  const save = async (how: () => Promise<void>) => {
    setAsked(true)
    await how()
    if (!ed.question()) setAsked(false)
  }
  const said = () => (
    <>
      <Text testTag="changes-count" role="strong" maxLines={1}>
        {ed.textError()?.split(':')[0] ?? plural(ed.changes(), 'change')}
      </Text>
      <Show when={ed.textError() === null}>
        <Text testTag="see-diff" role="small" tone="secondary" maxLines={1} onPress={() => setLooking(true)}>
          See the diff
        </Text>
      </Show>
    </>
  )
  const buttons = () => (
    <>
      <Button testTag="discard" kind="ghost" enabled={!ed.saving()} onPress={ed.discard}>
        Discard
      </Button>
      <Button
        testTag="save"
        kind="primary"
        loading={ed.saving()}
        enabled={iii.env.online && ed.dirty() && ed.textError() === null && ed.held().status !== 'gone'}
        onPress={() => void save(ed.save)}
      >
        Save
      </Button>
    </>
  )
  return (
    <>
      <Show when={ed.dirty() || ed.textError() !== null}>
        <Column testTag="save-bar">
          <Divider />
          <Show
            when={narrow()}
            fallback={
              <Row align="center" gap={8} padding={[12, 16]}>
                <Column weight={1}>{said()}</Column>
                {buttons()}
              </Row>
            }
          >
            <Column gap={10} padding={[12, 16]}>
              <Column>{said()}</Column>
              <Row testTag="save-buttons" align="center" gap={8} justify="end">
                {buttons()}
              </Row>
            </Column>
          </Show>
        </Column>
      </Show>
      <Sheet open={looking() && ed.dirty()} title={plural(ed.changes(), 'change')} onDismiss={() => setLooking(false)}>
        <Column gap={12} padding={16}>
          <Diff testTag="diff" kind="block" before={ed.base()} after={ed.draft()} max={0} />
          <Text role="small" tone="muted">
            Only these are written. Everything else in the value stays as it is in the store.
          </Text>
        </Column>
      </Sheet>
      <Conflicts
        editor={ed}
        open={asked() && ed.question() !== null}
        dismiss={() => {
          setAsked(false)
          ed.dismiss()
        }}
        answer={(mine) => void save(() => ed.answer(mine))}
      />
    </>
  )
}

/** The same field changed on both sides: both values, and the person picks, field by field. */
function Conflicts(props: {
  editor: Editor
  open: boolean
  dismiss: () => void
  answer: (mine: readonly boolean[]) => void
}) {
  const ed = props.editor
  const [mine, setMine] = createSignal<readonly boolean[]>([])
  const picked = (i: number) => mine()[i] ?? false
  return (
    <Sheet
      open={props.open}
      title="Changed on both sides"
      onDismiss={() => {
        setMine([])
        props.dismiss()
      }}
    >
      <Column gap={16} padding={16}>
        <Text role="small" tone="secondary">
          Nothing was saved yet. Somebody changed this after you began.
        </Text>
        <For each={ed.question()?.conflicts}>
          {(conflict, i) => (
            <Column testTag="conflict" gap={8}>
              <Text role="code">{pathText(conflict.path) || 'The value'}</Text>
              <Text role="small" tone="muted">
                In the store now
              </Text>
              <Diff testTag="theirs" kind="block" before={conflict.base} after={conflict.theirs} />
              <Text role="small" tone="muted">
                Yours
              </Text>
              <Diff testTag="mine" kind="block" before={conflict.base} after={conflict.mine} />
              <Segmented
                testTag="pick"
                options={["Keep the store's", 'Keep mine']}
                selected={picked(i()) ? 1 : 0}
                onSelect={(to) => {
                  const next = (ed.question()?.conflicts ?? []).map((_, at) => picked(at))
                  next[i()] = to === 1
                  setMine(next)
                }}
              />
            </Column>
          )}
        </For>
        <Button
          testTag="settle"
          kind="primary"
          onPress={() => {
            const answer = mine()
            setMine([])
            props.answer(answer)
          }}
        >
          Save
        </Button>
      </Column>
    </Sheet>
  )
}

/** `Written by checkout::confirm`, as far as it was seen. */
export function WrittenBy(props: { editor: Editor }) {
  return (
    <Show when={props.editor.last()}>
      {(last) => (
        <Column testTag="written" weight={1}>
          <Row gap={4}>
            <Text role="small" tone="secondary">
              {last().row.type === 'deleted' ? 'Deleted' : 'Written'}
            </Text>
            <Timestamp at={last().row.at} style="relative" role="small" tone="secondary" weight={1} />
          </Row>
          <Show when={last().by}>
            <Text role="small" tone="secondary" maxLines={1} overflow="middle">
              {`by ${last().by}`}
            </Text>
          </Show>
        </Column>
      )}
    </Show>
  )
}

/**
 * The writes of this key seen since the app began to watch. Outside the page's
 * padding: a row has its own, `inset`, the same as the section's title.
 */
export function LastWrites(props: { editor: Editor; inset: number }) {
  return (
    <Show when={props.editor.held().status !== 'loading'}>
      <Column testTag="last-writes">
        <Text role="micro" tone="muted" padding={[0, props.inset, 4, props.inset]}>
          LAST WRITES SEEN HERE
        </Text>
        <Show when={!props.editor.writes().length}>
          <Text testTag="no-writes" role="small" tone="secondary" padding={[8, props.inset]}>
            None since the app began to watch. Each write shows here as it happens, with who made it.
          </Text>
        </Show>
        <For each={props.editor.writes().slice(0, 5)}>
          {(row) => (
            <ListRow
              title={row.writer ?? 'Unknown writer'}
              subtitle={writeLine(row)}
              padding={[0, props.inset]}
              trailing={<Timestamp at={row.at} style="short" role="small" tone="muted" />}
            />
          )}
        </For>
      </Column>
    </Show>
  )
}

/** Rows of the block; the rest is a count. */
const MAX_LISTENERS = 10

/** Who reacts to the key (boards S4 and S6). Nothing while it is not known: that is not nobody. `inset` as LastWrites. */
export function WhoListens(props: { editor: Editor; inset: number }) {
  const who = useWatchers(pages.epoch, () => props.editor)
  return (
    <Show when={who.known()}>
      {(known) => (
        <Column testTag="who-listens">
          <Text role="micro" tone="muted" padding={[0, props.inset, 4, props.inset]}>
            WHO LISTENS
          </Text>
          <For
            each={known().list.slice(0, MAX_LISTENERS)}
            fallback={
              <Text testTag="no-listeners" role="small" tone="secondary" padding={[8, props.inset]}>
                No function observes its changes, or the calls that write it. One that reads it now and then is not seen
                here.
              </Text>
            }
          >
            {(one) => (
              <ListRow
                testTag="listener"
                padding={[0, props.inset]}
                leading={<StatusDot hue={one.exact ? 'teal' : 'amber'} />}
                title={one.name}
                subtitle={
                  [one.worker && `From ${one.worker}`, !one.exact && 'May react, depending on the change']
                    .filter(Boolean)
                    .join(' · ') || undefined
                }
              />
            )}
          </For>
          <Show when={known().total > MAX_LISTENERS}>
            <Text testTag="more-listeners" role="small" tone="muted" padding={[8, props.inset]}>
              {`And ${count(known().total - MAX_LISTENERS)} more`}
            </Text>
          </Show>
        </Column>
      )}
    </Show>
  )
}

export function copyValue(editor: Editor): void {
  const value = editor.draft()
  if (value === undefined) return
  void iii.clipboard.writeText(typeof value === 'string' ? value : jsonText(value)).then(
    () => iii.ui.toast(hasUnsafeNumber(value) ? 'Copied, with a number rounded' : 'Copied'),
    (err: unknown) => iii.ui.toast(readable(err), 'error'),
  )
}

/** Everything else that can be done to a key. `gone` runs after it was deleted. */
export async function keyMenu(anchor: NodeRef | null, editor: Editor, gone: () => void): Promise<void> {
  const { scope, key } = editor
  const pinned = isPinned(scope, key)
  const actions = [
    { label: pinned ? 'Unpin' : 'Pin', icon: pinned ? 'pin-off' : 'pin', run: () => void togglePin(scope, key) },
    { label: 'Copy the value', icon: 'copy', run: () => copyValue(editor) },
    { label: 'Copy the key', icon: 'key', run: () => void iii.clipboard.writeText(key) },
    { label: 'Follow the scope live', icon: 'activity', run: () => go('live', { scope }) },
    { label: 'Delete', icon: 'trash-2', destructive: true, run: () => void deleteKey(editor, gone) },
  ]
  const at = await iii.ui.actionMenu(anchor, {
    title: key,
    subtitle: scope,
    actions: actions.map(({ run: _, ...action }) => action),
  })
  actions[at]?.run()
}

async function deleteKey(editor: Editor, gone: () => void): Promise<void> {
  const { scope, key } = editor
  const sure = await iii.ui.confirm({
    title: `Delete ${key}?`,
    message: `It leaves ${scope} at once, and whatever watches it is told.`,
    confirm: 'Delete',
    destructive: true,
  })
  if (sure) await removeKey(editor, gone)
}

/** Deletes the key, and offers to put back what it held when it went, whatever was on screen. */
async function removeKey(editor: Editor, gone?: () => void): Promise<void> {
  const { scope, key } = editor
  let held = editor.held()
  let old: Json
  try {
    old = await inTurn(scope, key, () => {
      // A save may have been on its way until now.
      held = editor.held()
      return state.remove(scope, key)
    })
  } catch (err) {
    iii.ui.toast(`It was not deleted. ${readable(err)}`, 'error')
    return
  }
  editor.discard()
  gone?.()
  // A null says it held null or was not there; and a number too large cannot be written back as it was.
  const back = old === null ? held.status === 'ready' && held.value === null : !hasUnsafeNumber(old)
  if (!back) {
    iii.ui.toast(`${key} was deleted`)
    return
  }
  if (!(await iii.ui.toast(`${key} was deleted`, { action: 'Undo' }))) return
  const why = await writeNew(scope, key, old)
  iii.ui.toast(why ? `It was not put back. ${why}` : `${key} is back`, why ? 'error' : 'success')
}
