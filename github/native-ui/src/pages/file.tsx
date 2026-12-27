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
  createEffect,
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
import { approve, approveAsking, askForChanges, commentLine, commentReview, setViewed, toast } from '../actions'
import type { ChangedFile, Files, Item, Ref, Remark, Thread } from '../model/api'
import { keyOf, text, urlOf } from '../model/api'
import { type Draft, finder, type Row as Line, partsOf, placeOf, rowsFor, rowsOf, settle } from '../model/diff'
import { ROOM, ROW, threadWeight } from '../model/much'
import { count, fileName, folderOf, isMe } from '../model/say'
import { Moved, type Seen, useSeen } from '../seen'
import { filesSlot, itemSlot, useSlot, useWords, type Words, whoOn } from '../store'
import { Act, isWide, Keyed, LateLine, Read, Section, Some, under, Waiting } from '../ui'
import { refOf } from './item'
import { fileLine } from './pull'
import { Size, ThreadView, threadName, Write } from './shared'

// ── The review being written ────────────────────────────────────────────────

/** By who writes it and the pull request, for as long as the app is open: another page and back finds it. */
const [drafts, setDrafts] = createSignal<Record<string, Draft[]>>({})
const draftKey = (r: Ref) => `${whoOn(r.repo)} ${keyOf(r)}`
const draftOf = (r: Ref): Draft[] => drafts()[draftKey(r)] ?? []
const putDraft = (key: string, all: Draft[]) => setDrafts((d) => ({ ...d, [key]: all }))

/** The review's comments on the lines as they are now, or null when a push took one away: it says which. */
function settled(of: Reading): Remark[] | null {
  const files = of.files.value()
  const patchOf = (path: string) => files?.files.find((f) => f.path === path)?.patch ?? null
  const { at, lost } = settle(draftOf(of.at), files?.head ?? '', patchOf)
  if (!lost.length) return at
  toast(`Line ${lost[0].line} of ${fileName(lost[0].path)} changed since you wrote about it. Look at it again`, 'error')
  of.pick(lost[0].path)
  return null
}

/** Sends the comments with what is said in general. What went is taken out for whoever wrote it, and what was written since stays. */
async function sendReview(of: Reading, note: Words, go: (note: string, remarks: Remark[]) => Promise<boolean>) {
  const remarks = settled(of)
  if (!remarks) return
  const [key, went] = [draftKey(of.at), draftOf(of.at)]
  if (await note[2]((text) => go(text, remarks)))
    putDraft(
      key,
      (drafts()[key] ?? []).filter((d) => !went.includes(d)),
    )
}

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
  // A push may take out the file that is being read: it stays until the person goes on.
  const file = createMemo<ChangedFile | undefined>((was) => {
    if (!files.value()) return undefined
    const there = all().find((f) => f.path === path())
    return there ?? (was?.path === path() ? was : all()[0])
  })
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
  const seen = useSeen(item)
  seen.shows({ of: files, head: () => files.value()?.head ?? '', what: 'files' })
  const of: Reading = { at, files, item, all, index, file, go, read, pick: setPath, seen }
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
  seen: Seen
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
      <Read of={of.files} on={urlOf(of.at)}>
        <Show
          when={of.file()?.path}
          keyed
          fallback={<EmptyState icon="file" title="No files" description="Nothing changes here." />}
        >
          {(path: string) => (
            <Scroll weight={1} testTag="file">
              <Changes of={of} path={path} />
            </Scroll>
          )}
        </Show>
      </Read>
    </Page>
  )
}

/** The lines of a file, cut where somebody spoke or the person writes. */
function Changes(props: { of: Reading; path: string; collect?: boolean }) {
  const of = props.of
  const [on, setOn] = createSignal<number | null>(null)
  const [room, setRoom] = createSignal(ROOM)
  // While somebody writes about a line the file stays as they read it, whatever is pushed meanwhile.
  const read = createMemo<{ file?: ChangedFile; threads: Thread[]; head: string }>(
    (was) =>
      on() !== null
        ? was
        : {
            file: of.all().find((f) => f.path === props.path) ?? of.file(),
            threads: of.files.value()?.threads ?? [],
            head: of.files.value()?.head ?? '',
          },
    { threads: [], head: '' },
  )
  const file = createMemo(() => read().file)
  const threads = createMemo(() => read().threads.filter((t) => t.path === props.path))
  const every = createMemo(() => rowsOf(file()?.patch ?? ''))
  const find = createMemo(() => finder(every()))
  const rows = createMemo(() => every().slice(0, rowsFor(every(), find(), threads(), room())))
  // One further down than what is shown comes with its lines; it is not lost.
  const near = createMemo(() => threads().filter((t) => t.outdated || find()(t.line, t.side) < rows().length))
  const waiting = createMemo(() =>
    props.collect
      ? settle(
          draftOf(of.at).filter((d) => d.path === props.path),
          read().head,
          () => file()?.patch ?? null,
        ).at
      : [],
  )
  const cut = createMemo(() => {
    const cuts = waiting().map((d) => find()(d.line, d.side))
    const now = on()
    return partsOf(rows(), near(), now === null ? cuts : [...cuts, now])
  })
  // “I saw it” is said of the new lines: they take the place of the ones being written about, and the words stay.
  createEffect<string>((was) => {
    const now = of.seen.sha()
    if (was && was !== now) setOn(null)
    return now
  }, '')
  const may = () => !!of.item.value()?.can.review
  const touch = (row: number) => {
    if (!may() || !placeOf(rows()[row])) return
    setOn(on() === row ? null : row)
  }
  const write = async (body: string): Promise<boolean> => {
    const row = rows()[on() ?? -1]
    const place = placeOf(row)
    if (!place) return false
    const { head } = read()
    const remark: Remark = { path: props.path, ...place, body: body.trim() }
    if (props.collect) putDraft(draftKey(of.at), [...draftOf(of.at), { ...remark, sha: head, text: row.text }])
    else if (!(await commentLine(of.at, head, remark))) return false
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
              visible={!!item()}
              onPress={() => void iii.openUrl(`${item()?.card.url}/files`)}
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
            <Some each={cut().elsewhere} by={threadName} weigh={threadWeight}>
              {(t) => <ThreadView thread={t()} item={item() as Item} at={of.at} />}
            </Some>
          </Column>
          <Divider />
        </Show>
        <Keyed each={cut().parts} by={(part) => String(part.from)}>
          {(part) => {
            const end = () => part().from + part().rows.length - 1
            const drafted = () => waiting().filter((d) => find()(d.line, d.side) === end())
            return (
              <>
                <CodeView
                  testTag={`lines-${part().from}`}
                  text={part()
                    .rows.map((r: Line) => r.text)
                    .join('\n')}
                  language="diff"
                  lineNumbers
                  numbers={part().rows.map((r: Line) => r.after ?? r.before)}
                  highlight={on() === end() ? [part().rows.length] : null}
                  onSelect={(n) => touch(part().from + n - 1)}
                />
                <Show when={part().threads.length || drafted().length || on() === end()}>
                  <Column gap={16} padding={[14, 16]}>
                    <Show when={item()}>
                      <Some each={part().threads} by={threadName} weigh={threadWeight}>
                        {(t) => <ThreadView thread={t()} item={item() as Item} at={of.at} bare />}
                      </Some>
                    </Show>
                    <For each={drafted()}>
                      {(d) => (
                        <Text role="small" tone="muted">
                          {`Waits in your review: ${d.body}`}
                        </Text>
                      )}
                    </For>
                    <Show when={on() === end()}>
                      <Write
                        testTag="line"
                        repo={of.at.repo}
                        about={`line ${keyOf(of.at)} ${props.path} ${rows()[end()]?.text}`}
                        autofocus
                        placeholder={`Comment on line ${placeOf(rows()[end()])?.line}`}
                        label={props.collect ? 'Add' : 'Send'}
                        send={write}
                      />
                    </Show>
                  </Column>
                </Show>
              </>
            )
          }}
        </Keyed>
        <Show when={rows().length < every().length}>
          <Column padding={16}>
            <Button testTag="more-lines" kind="outline" small onPress={() => setRoom(room() + ROOM)}>
              {`Show more, ${count(every().length - rows().length, 'line')} left`}
            </Button>
          </Column>
        </Show>
      </Column>
    </Show>
  )
}

// ── Wide ────────────────────────────────────────────────────────────────────

function Desk(props: { of: Reading }) {
  const of = props.of
  const note = useWords(of.at.repo, `review ${keyOf(of.at)}`)
  const tight = () => under(1100)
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
      if (i && canAnswer(i) && of.seen.ready())
        void sendReview(of, note, (text, remarks) => approveAsking(of.at, of.seen.sha(), text, remarks))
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
        <Column width={tight() ? 272 : 288}>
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
            <Read of={of.files} on={urlOf(of.at)}>
              <Column testTag="files">
                <Some each={of.all()} by={(f) => f.path} weigh={() => 2 * ROW} at={of.index()}>
                  {(f) => (
                    <ListRow
                      testTag={`file-${f().path}`}
                      title={fileName(f().path)}
                      subtitle={fileLine(f())}
                      selected={of.file()?.path === f().path}
                      leading={
                        <Checkbox
                          testTag={`read-${f().path}`}
                          text=""
                          checked={f().viewed}
                          a11yLabel={`You read ${fileName(f().path)}`}
                          onChange={(on) => of.read(f(), on)}
                        />
                      }
                      trailing={<Size additions={f().additions} deletions={f().deletions} />}
                      onPress={() => of.pick(f().path)}
                    />
                  )}
                </Some>
              </Column>
            </Read>
          </Scroll>
          <Show when={tight()}>
            <Divider />
            <Review of={of} note={note} />
          </Show>
        </Column>
        <Divider vertical />
        <Column weight={1}>
          <Show when={of.file()?.path} keyed fallback={<Waiting of={of.files} on={urlOf(of.at)} />}>
            {(path: string) => (
              <>
                <Row gap={12} align="center" padding={[8, 20]}>
                  <Text role="codeSmall" weight={1} maxLines={1} overflow="middle">
                    {path}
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
                  <Changes of={of} path={path} collect />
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
            <Review of={of} note={note} fill />
          </Column>
        </Show>
      </Row>
    </Page>
  )
}
const canAnswer = (i: Item): boolean => i.can.review && i.card.state === 'OPEN'

/** What the person wrote about lines, which goes in one review with their answer. */
function Review(props: { of: Reading; note: Words; fill?: boolean }) {
  const of = props.of
  const [busy, setBusy] = createSignal('')
  const all = () => draftOf(of.at)
  const item = () => of.item.value()
  const mine = () => isMe(item()?.card.author, item()?.viewer ?? { login: '', name: null, bot: false })
  const words = () => all().length > 0 || !!props.note[0]().trim()
  /** The button that was pressed; who comes back to a review on its way sees it on each. */
  const turns = (how: string) => busy() === how || (!busy() && props.note[3]())
  const send = async (how: 'yes' | 'no' | 'say') => {
    if (busy()) return
    setBusy(how)
    // A remark goes to the lines as they are now; a yes, to what was read.
    const sha = how === 'say' ? (of.files.value()?.head ?? '') : of.seen.sha()
    const go = how === 'yes' ? approve : how === 'no' ? askForChanges : commentReview
    await sendReview(of, props.note, (text, remarks) => go(of.at, sha, text, remarks))
    setBusy('')
  }
  const drop = (d: Draft) => {
    const before = all()
    const key = draftKey(of.at)
    putDraft(
      key,
      before.filter((x) => x !== d),
    )
    void iii.ui.toast('Taken out of your review', { action: 'Undo' }).then((back) => {
      if (back) putDraft(key, before)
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
        <TextField testTag="note" placeholder="In general" lines={3} value={props.note[0]()} onChange={props.note[1]} />
        <Show
          when={!mine()}
          fallback={
            <Act
              testTag="review-say"
              width={-1}
              kind="primary"
              enabled={words()}
              loading={turns('say')}
              onPress={() => void send('say')}
            >
              {all().length ? `Send ${count(all().length, 'comment')}` : 'Send'}
            </Act>
          }
        >
          <Moved seen={of.seen} />
          <Act
            testTag="review-yes"
            about={of.seen.about()}
            keys="a"
            width={-1}
            kind="primary"
            enabled={of.seen.ready()}
            loading={turns('yes')}
            onPress={() => void send('yes')}
          >
            {all().length ? `Approve, send ${all().length}` : 'Approve'}
          </Act>
          <Act
            testTag="review-no"
            about={of.seen.about()}
            width={-1}
            kind="outline"
            enabled={words() && of.seen.ready()}
            loading={turns('no')}
            onPress={() => void send('no')}
          >
            Ask for changes
          </Act>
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
