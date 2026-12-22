/**
 * What a pull request changes, a file at a time (G17), and on a wide screen
 * beside the list of files and the person's review (G20). A touch on a line
 * writes about it: there at once on a phone, collected into one review on a
 * wide screen.
 */

import {
  type Accessor,
  Button,
  Card,
  Checkbox,
  CodeView,
  Column,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  IconButton,
  iii,
  type JsonObject,
  ListRow,
  Meter,
  Page,
  Row,
  Scroll,
  Show,
  Text,
  TextField,
  usePage,
} from '@iii-dev/native-ui'
import { approve, approveAsking, askForChanges, commentLine, commentReview, type Remark, setViewed } from '../actions'
import type { ChangedFile, Files, Item, Ref } from '../model/api'
import { keyOf, text } from '../model/api'
import { type Row as Line, type Part, partsOf, placeOf, rowAt, rowsOf } from '../model/diff'
import { count, fileName, folderOf, isMe } from '../model/say'
import { filesSlot, itemSlot, useSlot } from '../store'
import { isWide, LateLine, Section, Waiting } from '../ui'
import { refOf } from './item'
import { fileLine, Size } from './pull'
import { ThreadView, Write } from './shared'

// ── The review being written ────────────────────────────────────────────────

/** By pull request, for as long as the app is open: another page and back finds it. */
const [drafts, setDrafts] = createSignal<Record<string, Remark[]>>({})
const draftOf = (r: Ref): Remark[] => drafts()[keyOf(r)] ?? []
const putDraft = (r: Ref, all: Remark[]) => setDrafts((d) => ({ ...d, [keyOf(r)]: all }))

export function FilePage(props: { params: JsonObject }) {
  const at = refOf(props.params)
  const [path, setPath] = createSignal(text(props.params.path))
  const files = useSlot(() => filesSlot(at))
  const item = useSlot(() => itemSlot(at))
  const all = () => files.value()?.files ?? []
  const index = () =>
    Math.max(
      0,
      all().findIndex((f) => f.path === path()),
    )
  const file = (): ChangedFile | undefined => all()[index()]
  const go = (step: number) => {
    const next = all()[index() + step]
    if (next) setPath(next.path)
  }
  /** Shown at once; GitHub's answer puts it right. */
  const read = (f: ChangedFile, viewed: boolean) => {
    const v = files.value()
    if (!v) return
    const put = (to: boolean) =>
      files.put({
        ...v,
        files: v.files.map((x) => (x.path === f.path ? { ...x, viewed: to, changedSince: false } : x)),
      })
    put(viewed)
    void setViewed(at, f, viewed).then((ok) => {
      if (!ok) put(!viewed)
    })
  }
  const of: Reading = { at, files, item, all, index, file, go, read, pick: setPath }
  return (
    <Show when={isWide()} fallback={<Narrow of={of} />}>
      <Desk of={of} />
    </Show>
  )
}

interface Reading {
  at: Ref
  files: import('../store').Reading<Files>
  item: import('../store').Reading<Item>
  all: Accessor<ChangedFile[]>
  index: Accessor<number>
  file: Accessor<ChangedFile | undefined>
  go: (step: number) => void
  read: (f: ChangedFile, viewed: boolean) => void
  pick: (path: string) => void
}

function Narrow(props: { of: Reading }) {
  const of = props.of
  const page = usePage()
  const last = () => of.index() >= of.all().length - 1
  return (
    <Page
      title={of.file() ? fileName(of.file()?.path as string) : 'Files'}
      subtitle={
        of.file()
          ? `${folderOf(of.file()?.path as string)} · ${of.index() + 1} of ${of.files.value()?.total}`
          : `#${of.at.number}`
      }
      actions={
        <Show when={of.file()}>
          {(f: Accessor<ChangedFile>) => (
            <>
              <Size additions={f().additions} deletions={f().deletions} />
              <IconButton
                testTag="read"
                icon="check"
                active={f().viewed}
                label={f().viewed ? 'You read it. Take the mark off' : 'Mark as read'}
                onPress={() => of.read(f(), !f().viewed)}
              />
            </>
          )}
        </Show>
      }
      bottom={
        <Show when={of.file()}>
          <Row gap={12} align="center" padding={[12, 16]}>
            <IconButton
              testTag="file-before"
              icon="chevron-up"
              size={44}
              label="The file before"
              enabled={of.index() > 0}
              onPress={() => of.go(-1)}
            />
            <Text role="small" tone="muted" weight={1} align="center" maxLines={2}>
              {of.item.value()?.can.review && of.file()?.patch ? 'Touch a line to comment' : ''}
            </Text>
            <Button testTag="file-next" kind="primary" onPress={() => (last() ? page.pop() : of.go(1))}>
              {last() ? 'Done' : 'Next file'}
            </Button>
          </Row>
        </Show>
      }
    >
      <LateLine of={of.files} />
      <Show when={of.files.value()} fallback={<Waiting of={of.files} />}>
        <Show
          when={of.file()}
          keyed
          fallback={<EmptyState icon="file" title="No files" description="Nothing changes here." />}
        >
          {(f: ChangedFile) => (
            <Scroll weight={1} testTag="file">
              <Changes of={of} path={f.path} />
            </Scroll>
          )}
        </Show>
      </Show>
    </Page>
  )
}

/** The lines of a file, cut where somebody spoke or the person writes. */
function Changes(props: { of: Reading; path: string; collect?: boolean }) {
  const of = props.of
  const file = () => of.all().find((f) => f.path === props.path)
  const rows = createMemo(() => rowsOf(file()?.patch ?? ''))
  const threads = createMemo(() => (of.files.value()?.threads ?? []).filter((t) => t.path === props.path))
  const waiting = () => (props.collect ? draftOf(of.at).filter((d) => d.path === props.path) : [])
  const [on, setOn] = createSignal<number | null>(null)
  const cut = createMemo(() => {
    const cuts = waiting().map((d) => rowAt(rows(), d.line, d.side))
    const now = on()
    return partsOf(rows(), threads(), now === null ? cuts : [...cuts, now])
  })
  const may = () => !!of.item.value()?.can.review
  const touch = (row: number) => {
    if (!may() || !placeOf(rows()[row])) return
    setOn(on() === row ? null : row)
  }
  const write = async (body: string): Promise<boolean> => {
    const place = placeOf(rows()[on() ?? -1])
    if (!place) return false
    const remark: Remark = { path: props.path, ...place, body: body.trim() }
    if (props.collect) putDraft(of.at, [...draftOf(of.at), remark])
    else if (!(await commentLine(of.at, of.files.value()?.head ?? '', remark))) return false
    setOn(null)
    return true
  }
  const item = () => of.item.value()
  return (
    <Show
      when={file()?.patch}
      fallback={
        <EmptyState
          testTag="no-patch"
          icon="file"
          title="No lines to show here"
          description={file()?.noPatch ?? 'GitHub sends none for this file.'}
          actions={
            <Button
              small
              kind="outline"
              onPress={() => void iii.openUrl(`https://github.com/${of.at.repo}/pull/${of.at.number}/files`)}
            >
              Open on GitHub
            </Button>
          }
        />
      }
    >
      <Column testTag="changes">
        <Show when={cut().elsewhere.length && item()}>
          <Column gap={18} padding={16}>
            <Section title="On lines that changed since" />
            <For each={cut().elsewhere}>{(t) => <ThreadView thread={t} item={item() as Item} at={of.at} />}</For>
          </Column>
          <Divider />
        </Show>
        <For each={cut().parts}>
          {(part: Part) => {
            const end = part.from + part.rows.length - 1
            const drafted = () => waiting().filter((d) => rowAt(rows(), d.line, d.side) === end)
            return (
              <>
                <CodeView
                  testTag={`lines-${part.from}`}
                  text={part.rows.map((r: Line) => r.text).join('\n')}
                  language="diff"
                  lineNumbers
                  numbers={part.rows.map((r: Line) => r.after ?? r.before)}
                  highlight={on() === end ? [part.rows.length] : null}
                  onSelect={(n) => touch(part.from + n - 1)}
                />
                <Show when={part.threads.length || drafted().length || on() === end}>
                  <Column gap={16} padding={[14, 16]}>
                    <Show when={item()}>
                      <For each={part.threads}>
                        {(t) => <ThreadView thread={t} item={item() as Item} at={of.at} bare />}
                      </For>
                    </Show>
                    <For each={drafted()}>
                      {(d) => (
                        <Text role="small" tone="muted">
                          {`Waits in your review: ${d.body}`}
                        </Text>
                      )}
                    </For>
                    <Show when={on() === end}>
                      <Write
                        testTag="line"
                        autofocus
                        placeholder={`Comment on line ${placeOf(rows()[end])?.line}`}
                        label={props.collect ? 'Add' : 'Send'}
                        send={write}
                      />
                    </Show>
                  </Column>
                </Show>
              </>
            )
          }}
        </For>
      </Column>
    </Show>
  )
}

// ── Wide ────────────────────────────────────────────────────────────────────

function Desk(props: { of: Reading }) {
  const of = props.of
  const [note, setNote] = createSignal('')
  const tight = () => iii.env.width > 0 && iii.env.width < 1100
  const card = () => of.item.value()?.card
  const done = () => of.all().filter((f) => f.viewed).length
  const next = () => of.all()[of.index() + 1]
  const flip = () => {
    const f = of.file()
    if (f) of.read(f, !f.viewed)
  }
  const press = (id: string) => {
    if (id === 'next') of.go(1)
    else if (id === 'before') of.go(-1)
    else if (id === 'read') flip()
    else {
      const i = of.item.value()
      if (i && canAnswer(i)) {
        void approveAsking(of.at, of.files.value()?.head ?? '', note(), draftOf(of.at)).then((ok) => {
          if (!ok) return
          putDraft(of.at, [])
          setNote('')
        })
      }
    }
  }
  return (
    <Page
      title={card()?.title ?? 'Files'}
      subtitle={`${of.at.repo} #${of.at.number}, files`}
      actions={
        <Show when={card()?.pr}>
          <Size additions={card()?.pr?.additions ?? 0} deletions={card()?.pr?.deletions ?? 0} />
        </Show>
      }
      shortcuts={[
        { id: 'next', keys: 'j', label: 'The next file' },
        { id: 'before', keys: 'k', label: 'The file before' },
        { id: 'read', keys: 'v', label: 'Mark as read' },
        { id: 'approve', keys: 'a', label: 'Approve' },
      ]}
      onShortcut={press}
    >
      <Row weight={1} align="stretch">
        <Column width={tight() ? 240 : 288}>
          <Column gap={8} padding={[14, 16]}>
            <Section title="Files" aside={`${done()} of ${of.files.value()?.total ?? 0} read`} />
            <Meter
              values={[done()]}
              hues={['green']}
              labels={['Read']}
              max={of.files.value()?.total || 1}
              thickness={4}
            />
          </Column>
          <Scroll weight={1}>
            <LateLine of={of.files} />
            <Show when={of.files.value()} fallback={<Waiting of={of.files} />}>
              <Column testTag="files">
                <For each={of.all()}>
                  {(f) => (
                    <ListRow
                      testTag={`file-${f.path}`}
                      title={fileName(f.path)}
                      subtitle={fileLine(f)}
                      selected={of.file()?.path === f.path}
                      leading={
                        <Checkbox
                          testTag={`read-${f.path}`}
                          text=""
                          checked={f.viewed}
                          a11yLabel={`You read ${fileName(f.path)}`}
                          onChange={(on) => of.read(f, on)}
                        />
                      }
                      trailing={<Size additions={f.additions} deletions={f.deletions} />}
                      onPress={() => of.pick(f.path)}
                    />
                  )}
                </For>
              </Column>
            </Show>
          </Scroll>
          <Show when={tight()}>
            <Divider />
            <Review of={of} note={note()} setNote={setNote} />
          </Show>
        </Column>
        <Divider vertical />
        <Column weight={1}>
          <Show when={of.file()} keyed fallback={<Waiting of={of.files} />}>
            {(f: ChangedFile) => (
              <>
                <Row gap={12} align="center" padding={[8, 20]}>
                  <Text role="codeSmall" weight={1} maxLines={1} overflow="middle">
                    {f.path}
                  </Text>
                  <Button
                    testTag="mark-read"
                    keys="v"
                    small
                    kind="outline"
                    icon={of.file()?.viewed ? 'check' : undefined}
                    onPress={flip}
                  >
                    {of.file()?.viewed ? 'Read' : 'Mark as read'}
                  </Button>
                </Row>
                <Divider />
                <Scroll weight={1} testTag="file">
                  <Changes of={of} path={f.path} collect />
                  <Row justify="end" padding={16} visible={!!next()}>
                    <Button
                      testTag="read-next"
                      small
                      kind="outline"
                      onPress={() => {
                        const now = of.file()
                        if (now && !now.viewed) of.read(now, true)
                        of.go(1)
                      }}
                    >
                      {`Read, next: ${fileName(next()?.path ?? '')}`}
                    </Button>
                  </Row>
                </Scroll>
              </>
            )}
          </Show>
        </Column>
        <Show when={!tight()}>
          <Divider vertical />
          <Column width={304}>
            <Review of={of} note={note()} setNote={setNote} fill />
          </Column>
        </Show>
      </Row>
    </Page>
  )
}
const canAnswer = (i: Item): boolean => i.can.review && i.card.state === 'OPEN'

/** What the person wrote about lines, which goes in one review with their answer. */
function Review(props: { of: Reading; note: string; setNote: (s: string) => void; fill?: boolean }) {
  const of = props.of
  const [busy, setBusy] = createSignal('')
  const all = () => draftOf(of.at)
  const item = () => of.item.value()
  const mine = () => isMe(item()?.card.author, item()?.viewer ?? { login: '', name: null, bot: false })
  const words = () => all().length > 0 || !!props.note.trim()
  const send = async (how: 'yes' | 'no' | 'say') => {
    if (busy()) return
    setBusy(how)
    const sha = of.files.value()?.head ?? ''
    const go = how === 'yes' ? approve : how === 'no' ? askForChanges : commentReview
    const ok = await go(of.at, sha, props.note, all())
    setBusy('')
    if (!ok) return
    putDraft(of.at, [])
    props.setNote('')
  }
  const drop = (d: Remark) => {
    const before = all()
    putDraft(
      of.at,
      before.filter((x) => x !== d),
    )
    void iii.ui.toast('Taken out of your review', { action: 'Undo' }).then((back) => {
      if (back) putDraft(of.at, before)
    })
  }
  const list = () => (
    <Column gap={12} testTag="review">
      <Section title="Your review" aside={all().length ? `${all().length} to send` : undefined} />
      <Text role="small" tone="muted" visible={!all().length}>
        Press a line to write about it. Your comments wait here and go together, with your answer.
      </Text>
      <For each={all()}>
        {(d) => (
          <Card gap={4} padding={[8, 8, 10, 12]} onPress={() => of.pick(d.path)}>
            <Row gap={8} align="center">
              <Text role="codeSmall" tone="muted" weight={1} maxLines={1} overflow="middle">
                {`${fileName(d.path)}, line ${d.line}`}
              </Text>
              <IconButton testTag="drop-draft" size={28} icon="x" label="Take it out" onPress={() => drop(d)} />
            </Row>
            <Text>{d.body}</Text>
          </Card>
        )}
      </For>
    </Column>
  )
  const answers = () => (
    <Show when={item() && canAnswer(item() as Item)}>
      <Column gap={8} padding={16}>
        <TextField testTag="note" placeholder="In general" lines={3} value={props.note} onChange={props.setNote} />
        <Show
          when={!mine()}
          fallback={
            <Button
              testTag="review-say"
              width={-1}
              kind="primary"
              enabled={words()}
              loading={busy() === 'say'}
              onPress={() => void send('say')}
            >
              {all().length ? `Send ${count(all().length, 'comment')}` : 'Send'}
            </Button>
          }
        >
          <Button
            testTag="review-yes"
            keys="a"
            width={-1}
            kind="primary"
            loading={busy() === 'yes'}
            onPress={() => void send('yes')}
          >
            {all().length ? `Approve, send ${all().length}` : 'Approve'}
          </Button>
          <Button
            testTag="review-no"
            width={-1}
            kind="outline"
            enabled={words()}
            loading={busy() === 'no'}
            onPress={() => void send('no')}
          >
            Ask for changes
          </Button>
        </Show>
      </Column>
    </Show>
  )
  return (
    <Show
      when={props.fill}
      fallback={
        <Column>
          <Column padding={16}>{list()}</Column>
          {answers()}
        </Column>
      }
    >
      <Scroll weight={1} padding={16}>
        {list()}
      </Scroll>
      <Divider />
      {answers()}
    </Show>
  )
}
