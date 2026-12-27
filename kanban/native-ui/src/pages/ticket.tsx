/**
 * The ticket screen (design §6): the root's detail and the `ticket` page. A
 * Page whose body is one List: the ticket's head in its header (the parent
 * strip, the title, the chips, the Done warning, the description in
 * Markdown, the subtasks, the linked tickets) and the activity as its items,
 * comments threaded; the comment composer in the Page's bottom slot.
 */

import {
  type Bound,
  Button,
  Card,
  Chip,
  Column,
  createEffect,
  createList,
  createMemo,
  createSignal,
  EmptyState,
  For,
  Icon,
  IconButton,
  iii,
  itemHandler,
  type JsonObject,
  List,
  ListRow,
  Markdown,
  type MenuAction,
  type NodeRef,
  on,
  onCleanup,
  onMount,
  Page,
  Progress,
  Row,
  Segmented,
  Show,
  Spinner,
  StatusPanel,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import type { ActivityFilter } from '../activity'
import { type Brief, type Claim, kanban, type Summary, type Ticket } from '../api'
import type { WriteKind } from '../board'
import {
  agoLong,
  hueOf,
  pillIcon,
  plural,
  priorityLabel,
  STEP_ICON,
  STEP_TONE,
  shareText,
  statusLabel,
  statusStep,
} from '../format'
import { FILTERS, type Item, ticketItems } from '../items'
import { type LinkedTicket, TICKET_HREF } from '../links'
import { doneWarning, subtaskDefaults } from '../rules'
import {
  agentOf,
  columns,
  hasCode,
  holderIcon,
  meta,
  moveTicket,
  nameOf,
  now,
  OFFLINE,
  onChange,
  online,
  projects,
  readable,
  releases,
  signed,
  toast,
  wrote,
} from '../state'
import { pick, pickAgent } from './pick'

export function TicketPage(props: { params: JsonObject }) {
  return <TicketView ticketKey={typeof props.params.key === 'string' ? props.params.key : ''} />
}

interface LinkRow {
  ticket: Summary
  relation: string
}

/** One row per linked ticket, whichever side of the link it is on. */
function mergeLinks(mentions: readonly Summary[], mentionedBy: readonly Summary[]): LinkRow[] {
  const rows = new Map<string, LinkRow>()
  for (const t of mentions) rows.set(t.id, { ticket: t, relation: 'mentioned here' })
  for (const t of mentionedBy) rows.set(t.id, { ticket: t, relation: rows.has(t.id) ? 'both ways' : 'mentions this' })
  return [...rows.values()]
}

/** Unsent comments by ticket: opening another card in the detail, or a page on top, keeps what was typed. */
const drafts = new Map<string, string>()

export function TicketView(props: { ticketKey: string }) {
  const [ticket, setTicket] = createSignal<Ticket | null>(null)
  const [error, setError] = createSignal<string | null>(null)
  const [links, setLinks] = createSignal<LinkRow[]>([])
  const [parentView, setParentView] = createSignal<Ticket | null>(null)
  const [filter, setFilter] = createSignal<ActivityFilter>('all')
  const [replyTo, setReplyTo] = createSignal<{ id: string; who: string } | null>(null)
  const [draft, setDraftSignal] = createSignal(drafts.get(props.ticketKey) ?? '')
  const setDraft = (next: string | ((now: string) => string)) => {
    const value = setDraftSignal(next as never) as string
    if (value) drafts.set(props.ticketKey, value)
    else drafts.delete(props.ticketKey)
  }
  const [sending, setSending] = createSignal(false)
  const [busy, setBusy] = createSignal(0)
  const [allSubs, setAllSubs] = createSignal(false)
  /** Long comments shown whole. */
  const [expanded, setExpanded] = createSignal<ReadonlySet<string>>(new Set())
  const rows = createList<Item>({ key: 'key', kind: 'kind' })
  const timers = new Map<string, number>()
  let menuButton: NodeRef | undefined
  let composer: NodeRef | undefined
  let statusChip: NodeRef | undefined
  let priorityChip: NodeRef | undefined
  onCleanup(() => {
    for (const timer of timers.values()) clearTimeout(timer)
  })

  /** Shows `next` unless it is another ticket's or older than what is shown (an event can land first). */
  const show = (next: Ticket): boolean => {
    const shown = ticket()
    if (shown) {
      const [at, shownAt] = [Date.parse(next.updated_at), Date.parse(shown.updated_at)]
      if (next.id !== shown.id || at < shownAt || (at === shownAt && next.activity.length < shown.activity.length))
        return false
    }
    setTicket(next)
    setError(null)
    return true
  }

  let asked = 0
  /** Reads the ticket; a `quiet` read keeps what is shown when it fails. */
  const read = async (quiet = false) => {
    const ask = ++asked
    try {
      const next = await kanban.ticket(ticket()?.id ?? props.ticketKey)
      if (ask === asked) show(next)
    } catch (err) {
      if (ask === asked && (!quiet || !ticket())) setError(readable(err))
    }
  }

  let linksAsked = 0
  const readLinks = async () => {
    const ask = ++linksAsked
    try {
      const result = await kanban.links(ticket()?.id ?? props.ticketKey)
      if (ask === linksAsked) setLinks(mergeLinks(result.mentions, result.mentioned_by))
    } catch {
      // An older worker has no links: the section stays hidden.
    }
  }

  let parentAsked = 0
  const readParent = async () => {
    const id = ticket()?.parent_id
    const ask = ++parentAsked
    if (!id) return setParentView(null)
    try {
      const parent = await kanban.ticket(id)
      // Never an older version over a newer one (an answer can be overtaken, like the ticket's own in show()).
      if (ask === parentAsked)
        setParentView((shown) =>
          shown && shown.id === parent.id && Date.parse(shown.updated_at) > Date.parse(parent.updated_at)
            ? shown
            : parent,
        )
    } catch {
      // The strip shows the parent the ticket carries.
    }
  }

  /** A burst of events is one read. */
  const soon = (name: string, run: () => unknown, ms = 300) => {
    const timer = timers.get(name)
    if (timer !== undefined) clearTimeout(timer)
    timers.set(
      name,
      setTimeout(() => {
        timers.delete(name)
        void run()
      }, ms),
    )
  }

  onMount(() => {
    void read()
    void readLinks()
  })
  createEffect(
    on(
      () => ticket()?.parent_id,
      () => void readParent(),
    ),
  )
  // The text of a ticket names other tickets: the links follow each new version.
  createEffect(
    on(
      () => ticket()?.updated_at,
      (at, before) => {
        if (at && before) soon('links', readLinks, 500)
      },
    ),
  )
  // The engine back: what the bus said meanwhile is lost; read again.
  createEffect(
    on(
      () => iii.env.online,
      (now, before) => {
        if (now && before === false && iii.env.visible) {
          void read(true)
          void readLinks()
        }
      },
    ),
  )
  // Back on screen: what changed meanwhile.
  createEffect(
    on(
      () => iii.env.visible,
      (visible, before) => {
        if (visible && before === false) {
          void read(true)
          void readLinks()
        }
      },
    ),
  )

  onCleanup(
    onChange((event) => {
      const own = ticket()
      const s = event.ticket
      if (!s) return soon('self', () => read(true))
      if (!own) {
        if (s.key.toLowerCase() === props.ticketKey.toLowerCase()) soon('self', () => read(true))
        return
      }
      // Itself, or one of its subtasks: the list and the progress are the worker's to count.
      if (s.id === own.id || s.parent_id === own.id || own.children.some((c) => c.id === s.id))
        soon('self', () => read(true))
      // Its parent or a sibling: the strip.
      if (own.parent_id && (s.id === own.parent_id || s.parent_id === own.parent_id)) soon('parent', readParent)
      // A linked ticket, or a text that may cite this one.
      if (links().some((l) => l.ticket.id === s.id) || event.event === 'comment.created') soon('links', readLinks, 500)
    }),
  )

  const deleted = () => !!ticket()?.deleted_at
  const editable = () => !!ticket() && !deleted() && online() && busy() === 0
  const who = {
    name: signed,
    hue: (id: string) => hueOf(agentOf(id)?.color),
    person: (id: string) => id === 'user' || !!agentOf(id)?.person,
  }

  /** The tickets the text may link to: the ones the worker says it mentions or is mentioned by. */
  const linked = createMemo<LinkedTicket[]>(() =>
    links().map(({ ticket: t }) => ({ key: t.key, title: t.title, status: statusLabel(columns(), t.status) })),
  )

  // Everything below the head is an item: the host draws only what is on screen (design §6.2).
  createEffect(() => {
    const t = ticket()
    if (!t) return rows.set([])
    const m = meta()
    rows.set(
      ticketItems({
        ticket: t,
        filter: filter(),
        columns: columns(),
        done: m?.done ?? '',
        canceled: m?.canceled ?? null,
        who,
        now: now(),
        linked: linked(),
        links: links().filter((l) => l.ticket.id !== t.parent_id && !t.children.some((c) => c.id === l.ticket.id)),
        expanded: expanded(),
        allSubtasks: allSubs(),
        editable: editable(),
      }),
    )
  })
  const fold = (item: Item, open: boolean) => {
    const id = item.comment
    if (!id) return
    setExpanded((now) => {
      const next = new Set(now)
      if (open) next.add(id)
      else next.delete(id)
      return next
    })
  }

  const follow = (href: string) => {
    if (href.startsWith(TICKET_HREF)) {
      const key = href.slice(TICKET_HREF.length)
      if (linked().some((l) => l.key === key)) void iii.nav.push('ticket', { key })
      else toast("This link can't be opened here")
    } else if (/^(https?:\/\/|mailto:)/i.test(href) && !/^https?:\/\/[^/?#]*@/i.test(href)) {
      // A web address with a user name or password in it (https://user:pw@host) is refused: it hides where it goes.
      iii.openUrl(href).catch((err: unknown) => toast(readable(err), 'error'))
    } else toast("This link can't be opened here")
  }
  const openTicket = (key: string) => void iii.nav.push('ticket', { key })

  /** One write of this ticket: on screen and on the board when it lands; a failure says why and reads again. */
  const save = async (
    work: () => Promise<Ticket | null>,
    failure = "Couldn't save",
    kind: WriteKind = {},
  ): Promise<boolean> => {
    if (!online()) {
      toast(OFFLINE, 'error')
      return false
    }
    setBusy((b) => b + 1)
    try {
      const next = await work()
      if (next) {
        wrote(next, kind)
        show(next)
      }
      return !!next
    } catch (err) {
      toast(`${failure}: ${readable(err)}`, 'error')
      void read(true)
      return false
    } finally {
      setBusy((b) => b - 1)
    }
  }
  const patch = (changes: JsonObject) => {
    const t = ticket()
    return t ? save(() => kanban.update(t.id, changes)) : Promise.resolve(false)
  }

  /** A write on other tickets (subtasks): one after the other; then this ticket is read again either way. */
  const each = async (children: readonly Brief[], work: (child: Brief) => Promise<Ticket>) => {
    if (!online()) return toast(OFFLINE, 'error')
    setBusy((b) => b + 1)
    try {
      for (const child of children) wrote(await work(child))
    } catch (err) {
      toast(readable(err), 'error')
    } finally {
      setBusy((b) => b - 1)
      void read(true)
    }
  }
  /** Subtasks moved to a column, one after the other, each through its card's queue (moveTicket); stops at a failure. */
  const moveAll = async (children: readonly Brief[], status: string) => {
    if (!online()) return toast(OFFLINE, 'error')
    setBusy((b) => b + 1)
    try {
      for (const child of children) if (!(await moveTicket(child.id, status, undefined, child.status))) break
    } finally {
      setBusy((b) => b - 1)
      void read(true)
    }
  }

  const changeStatus = async () => {
    const t = ticket()
    if (!t) return
    const cols = columns()
    const choice = await iii.ui.actionMenu(statusChip ?? null, {
      title: `Move ${t.key} to`,
      actions: cols.map((c) => ({ label: c.label, checked: c.id === t.status })),
    })
    const column = cols[choice]
    if (column && column.id !== t.status && editable()) {
      const next = await moveTicket(t.id, column.id, undefined, t.status)
      if (next) show(next)
    }
  }

  const changePriority = async () => {
    const t = ticket()
    const priorities = meta()?.priorities ?? []
    if (!t) return
    const values = priorities.includes(t.priority) ? priorities : [...priorities, t.priority]
    const choice = await iii.ui.actionMenu(priorityChip ?? null, {
      title: 'Priority',
      actions: values.map((p) => ({ label: priorityLabel(p), checked: p === t.priority })),
    })
    const priority = values[choice]
    if (priority && priority !== t.priority) await patch({ priority })
  }

  const changeAssignee = async () => {
    const t = ticket()
    if (!t) return
    const picked = await pickAgent(t.assignee)
    if (picked !== undefined && picked !== t.assignee) await patch({ assignee: picked })
  }

  const changeFacet = async (kind: 'project' | 'release') => {
    const t = ticket()
    if (!t) return
    const current = kind === 'project' ? t.project_id : t.release_id
    const picked = await pick({ kind, current })
    if (picked && picked.value !== current) await patch({ [kind]: picked.value })
  }

  const addLabel = async () => {
    const t = ticket()
    if (!t) return
    const picked = await pick({ kind: 'label', exclude: t.labels })
    if (picked?.value) await patch({ add_labels: [picked.value] })
  }

  const labelMenu = async (label: string) => {
    const choice = await iii.ui.actionMenu(null, {
      title: label,
      actions: [{ label: `Remove label ${label}`, icon: 'x', destructive: true }],
    })
    if (choice === 0) await patch({ remove_labels: [label] })
  }

  const edit = async (field: 'title' | 'description') => {
    const t = ticket()
    if (!online()) return toast(OFFLINE, 'error')
    if (!t || !editable()) return
    await rewrite(field, t, t[field])
  }

  /** The editor over `base`, the ticket as it was read; `mine` is what it starts with. */
  const rewrite = async (field: 'title' | 'description', base: Ticket, mine: string): Promise<void> => {
    const result = await iii.nav.push<{ text: string }>('text', {
      title: field === 'title' ? 'Edit title' : 'Edit description',
      initial: mine,
      multiline: field === 'description',
    })
    const text = typeof result?.text === 'string' ? result.text : null
    if (text === null) return
    const value = field === 'title' ? text.trim() : text
    if ((field === 'title' && !value) || value === base[field]) return
    await saveText(field, base, value)
  }

  /** A text somebody else changed after `base` is not written over unseen: the person says which one stays. */
  const saveText = async (field: 'title' | 'description', base: Ticket, value: string): Promise<void> => {
    let theirs: Ticket | null = null
    await save(async () => {
      try {
        return await kanban.update(base.id, { [field]: value, if_unchanged_since: base.updated_at })
      } catch (err) {
        if (!hasCode(err, 'EDIT_CONFLICT')) throw err
        theirs = await kanban.ticket(base.id)
        return null
      }
    })
    const now = theirs as Ticket | null
    if (!now) return
    show(now)
    const last = now.activity.filter((a) => a.changes.some((c) => c.field === field)).pop()
    const choice = await iii.ui.actionMenu(null, {
      title: `${last ? signed(last.actor, last.owner) : 'Somebody'} changed the ${field} while you were writing`,
      subtitle: now[field].slice(0, 300) || '(empty)',
      actions: [
        { label: 'Save mine over theirs', icon: 'check' },
        { label: 'Go on editing mine', icon: 'pencil' },
        { label: 'Drop mine, keep theirs', icon: 'x', destructive: true },
      ],
    })
    if (choice === 0) await saveText(field, now, value)
    // Dismissed too: what was written is not lost by a tap beside the menu.
    else if (choice !== 2) await rewrite(field, now, value)
  }

  const addSubtask = async () => {
    const t = ticket()
    if (!t) return
    const defaults = subtaskDefaults(t, projects(), releases(), columns()[0]?.id)
    const result = await iii.nav.push<{ key: string }>('new', defaults)
    if (result?.key) {
      toast(`Created ${result.key}`, 'success')
      void read(true)
    }
  }

  const addExisting = async () => {
    const t = ticket()
    if (!t) return
    const picked = await pick({ kind: 'ticket', mode: 'attach', self: t.id })
    if (picked?.value) {
      const child = picked.value
      if (await save(() => kanban.update(child, { parent: t.key }))) void read(true)
    }
  }

  const setParent = async () => {
    const t = ticket()
    if (!t) return
    const picked = await pick({ kind: 'ticket', mode: 'parent', self: t.id })
    if (picked?.value) await patch({ parent: picked.value })
  }

  const detach = async () => {
    const t = ticket()
    if (!t?.parent) return
    const ok = await iii.ui.confirm({
      title: `Detach from ${t.parent.key}?`,
      message: 'It stays on the board as a ticket of its own, with its own project and release.',
      confirm: 'Detach',
    })
    if (ok) await patch({ parent: null })
  }

  const toggleDeleted = async () => {
    const t = ticket()
    if (!t) return
    const restoring = !!t.deleted_at
    const ok = await iii.ui.confirm(
      restoring
        ? { title: 'Restore this ticket?', message: 'It returns to its column on the board.', confirm: 'Restore' }
        : {
            title: 'Delete this ticket?',
            message: 'It disappears from the board but stays in the board file, and its comments are kept.',
            confirm: 'Delete',
            destructive: true,
          },
    )
    if (!ok) return
    await save(
      () => (restoring ? kanban.restore(t.id) : kanban.remove(t.id)),
      restoring ? "Couldn't restore" : "Couldn't delete",
      restoring ? { entered: true } : {},
    )
  }

  const menu = async () => {
    const t = ticket()
    if (!t) return
    const items: [MenuAction, () => unknown][] = []
    if (!t.deleted_at) {
      items.push([{ label: 'Edit title', icon: 'pencil' }, () => edit('title')])
      items.push([{ label: 'Edit description', icon: 'pencil' }, () => edit('description')])
      if (!t.parent_id) {
        items.push([{ label: 'Add subtask', icon: 'circle-plus' }, addSubtask])
        items.push([{ label: 'Add existing ticket…', icon: 'list-tree' }, addExisting])
      }
      if (t.parent) items.push([{ label: `Detach from ${t.parent.key}`, icon: 'list-tree' }, detach])
      else if (!t.children.length) items.push([{ label: 'Set parent…', icon: 'list-tree' }, setParent])
    }
    items.push([
      { label: 'Copy key', icon: 'copy' },
      async () => {
        await iii.clipboard.writeText(t.key)
        toast(`Copied ${t.key}`)
      },
    ])
    items.push([
      { label: 'Share', icon: 'share-2' },
      () => iii.share({ text: shareText(t.key, t.title), title: t.key }),
    ])
    items.push([{ label: 'Refresh', icon: 'refresh-cw' }, () => Promise.all([read(), readLinks()])])
    items.push(
      t.deleted_at
        ? [{ label: 'Restore ticket…', icon: 'rotate-ccw' }, toggleDeleted]
        : [{ label: 'Delete ticket', icon: 'trash', destructive: true }, toggleDeleted],
    )
    const choice = await iii.ui.actionMenu(menuButton ?? null, {
      title: t.key,
      subtitle: t.title,
      actions: items.map(([action]) => action),
    })
    const run = items[choice]?.[1]
    if (!run) return
    try {
      await run()
    } catch (err) {
      toast(readable(err), 'error')
    }
  }

  const reply = (item: Item) => {
    if (!item.canReply || !item.root) return
    setReplyTo({ id: item.root, who: item.who ?? '' })
    if (composer) iii.ui.focus(composer)
  }

  const commentMenu = async (item: Item) => {
    if (!item.comment) return
    const choice = await iii.ui.actionMenu(null, {
      title: item.who,
      actions: [
        ...(item.canReply ? [{ label: 'Reply', icon: 'corner-down-right' }] : []),
        { label: 'Copy text', icon: 'copy' },
      ],
    })
    const body = ticket()?.comments.find((c) => c.id === item.comment)?.body ?? ''
    if (choice === 0 && item.canReply) reply(item)
    else if (choice >= 0) {
      await iii.clipboard.writeText(body)
      toast('Copied the comment')
    }
  }

  const send = async () => {
    const t = ticket()
    const sent = draft()
    const body = sent.trim()
    if (!t || !body || sending()) return
    if (!online()) return toast(OFFLINE, 'error')
    setSending(true)
    try {
      const next = await kanban.comment(t.id, body, replyTo()?.id ?? null)
      wrote(next)
      show(next)
      setReplyTo(null)
      // What was sent leaves the field; what was typed meanwhile stays.
      setDraft((now) => (now.startsWith(sent) ? now.slice(sent.length).trimStart() : now))
    } catch (err) {
      toast(`Couldn't send the comment: ${readable(err)}`, 'error')
    } finally {
      setSending(false)
    }
  }

  const step = () => {
    const t = ticket()
    const m = meta()
    return t && m ? statusStep(m.columns, t.status, m.done, m.canceled) : 'unknown'
  }
  const hiddenChanges = () => {
    const t = ticket()
    return t ? t.activity_total - t.activity.length : 0
  }

  return (
    <Page
      testTag="ticket"
      title={ticket()?.key ?? props.ticketKey}
      subtitle={ticket() ? (deleted() ? 'Deleted' : statusLabel(columns(), ticket()?.status ?? '')) : null}
      subtitleMono={false}
      actions={
        <IconButton
          testTag="ticket-menu"
          ref={(node) => {
            menuButton = node
          }}
          visible={!!ticket()}
          icon="ellipsis-vertical"
          label="Ticket menu"
          onPress={() => void menu()}
        />
      }
      top={
        <Show when={deleted()}>
          <StatusPanel
            testTag="deleted"
            variant="warn"
            headline="This ticket was deleted"
            detail="It is hidden from the board but the row is still in the board file."
            padding={[8, 12]}
            action={
              <Button testTag="restore" small enabled={online() && busy() === 0} onPress={() => void toggleDeleted()}>
                Restore
              </Button>
            }
          />
        </Show>
      }
      bottom={
        <Show when={ticket() && !deleted()}>
          <Column gap={4} padding={[6, 12]}>
            <Show when={replyTo()}>
              {(r: () => { id: string; who: string }) => (
                <Row testTag="replying" gap={8}>
                  <Icon name="corner-down-right" size={14} tone="muted" />
                  <Text role="small" tone="muted" weight={1}>{`Replying to ${r().who}`}</Text>
                  <Button testTag="cancel-reply" small kind="ghost" onPress={() => setReplyTo(null)}>
                    Cancel
                  </Button>
                </Row>
              )}
            </Show>
            <Row gap={8}>
              <TextField
                testTag="composer"
                ref={(node) => {
                  composer = node
                }}
                weight={1}
                lines={2}
                value={draft()}
                onChange={setDraft}
                placeholder={replyTo() ? 'Write a reply…' : 'Add a comment…'}
              />
              <Show when={!sending()} fallback={<Spinner testTag="sending" />}>
                <IconButton
                  testTag="send"
                  icon="send"
                  label={replyTo() ? 'Reply' : 'Comment'}
                  tone="accent"
                  enabled={online() && draft().trim().length > 0}
                  onPress={() => void send()}
                />
              </Show>
            </Row>
          </Column>
        </Show>
      }
    >
      <Show
        when={ticket()}
        fallback={
          <Show when={error()} fallback={<Spinner testTag="ticket-loading" padding={32} />}>
            {(message: () => string) => (
              <EmptyState
                testTag="ticket-error"
                icon="triangle-alert"
                title="That ticket could not be opened"
                description={message()}
                actions={
                  <Button testTag="ticket-retry" enabled={online()} onPress={() => void read()}>
                    Retry
                  </Button>
                }
              />
            )}
          </Show>
        }
      >
        {(t: () => Ticket) => (
          <List
            testTag="activity"
            weight={1}
            source={rows}
            gap={8}
            contentPadding={[0, 12, 16, 12]}
            header={
              <Column gap={12} padding={[12, 4]}>
                <Show when={t().parent}>
                  {(p: () => Brief) => {
                    const progress = () => {
                      const v = parentView()
                      return v && v.id === p().id && v.progress.total ? `${v.progress.done}/${v.progress.total}` : ''
                    }
                    return (
                      <Card testTag="parent" gap={4} onPress={() => openTicket(p().key)}>
                        <Row gap={6}>
                          <Icon name="corner-down-right" size={14} tone="muted" />
                          <Text role="small" tone="muted">
                            Subtask of
                          </Text>
                          <Text role="idSmall">{p().key}</Text>
                          <Text role="small" weight={1} maxLines={1}>
                            {p().deleted_at ? `${p().title} (deleted)` : p().title}
                          </Text>
                          <Text role="small" tone="muted" visible={!!progress()}>
                            {progress()}
                          </Text>
                        </Row>
                      </Card>
                    )
                  }}
                </Show>
                <Text testTag="title" role="title" onPress={() => void edit('title')}>
                  {t().title || t().key}
                </Text>
                <Row gap={6} wrap>
                  <Chip
                    testTag="status"
                    ref={(node) => {
                      statusChip = node
                    }}
                    icon={STEP_ICON[step()]}
                    tone={STEP_TONE[step()]}
                    text={deleted() ? 'Deleted' : statusLabel(columns(), t().status)}
                    enabled={editable()}
                    onPress={() => void changeStatus()}
                  />
                  <Chip
                    testTag="priority"
                    ref={(node) => {
                      priorityChip = node
                    }}
                    text={priorityLabel(t().priority)}
                    tone={priorityTone(t().priority, meta()?.priorities ?? [])}
                    enabled={editable()}
                    onPress={() => void changePriority()}
                  />
                  <Chip
                    testTag="assignee"
                    icon={holderIcon(t().assignee)}
                    hue={hueOf(agentOf(t().assignee)?.color)}
                    text={t().assignee ? signed(t().assignee as string, t().assignee_owner) : 'Unassigned'}
                    enabled={editable()}
                    onPress={() => void changeAssignee()}
                  />
                  <Chip
                    testTag="project"
                    icon="folder"
                    hue={hueOf(projects().find((p) => p.id === t().project_id)?.color)}
                    text={
                      t().project_id
                        ? (projects().find((p) => p.id === t().project_id)?.name ?? 'Project')
                        : 'No project'
                    }
                    enabled={editable()}
                    onPress={() => void changeFacet('project')}
                  />
                  <Chip
                    testTag="release"
                    icon="rocket"
                    text={
                      t().release_id
                        ? (releases().find((r) => r.id === t().release_id)?.name ?? 'Release')
                        : 'No release'
                    }
                    enabled={editable()}
                    onPress={() => void changeFacet('release')}
                  />
                </Row>
                <Row gap={6} wrap>
                  <For each={t().labels}>
                    {(label) => (
                      <Chip text={label} selected enabled={editable()} onPress={() => void labelMenu(label)} />
                    )}
                  </For>
                  <Chip
                    testTag="add-label"
                    icon="plus"
                    text="Label"
                    enabled={editable()}
                    onPress={() => void addLabel()}
                  />
                  <For each={t().pills}>{(pill) => <Chip icon={pillIcon(pill.icon)} text={pill.text} />}</For>
                </Row>
                <Show when={t().claim}>
                  {(claim: () => Claim) => (
                    <Text testTag="claim" role="small" tone="secondary">
                      {`${signed(claim().by, claim().owner)} took this ${agoLong(claim().at, now())} and is working on it`}
                    </Text>
                  )}
                </Show>
                <Text testTag="meta" role="small" tone="muted">
                  {`Updated ${agoLong(t().updated_at, now())} · Created ${agoLong(t().created_at, now())} by ${nameOf(t().created_by)}`}
                </Text>
                <DoneWarning ticket={t()} busy={!editable()} onEach={each} onMoveAll={moveAll} onShow={show} />
                <Row gap={8}>
                  <Text role="micro" tone="muted" weight={1}>
                    Description
                  </Text>
                  <Button
                    testTag="edit-description"
                    small
                    kind="ghost"
                    enabled={editable()}
                    onPress={() => void edit('description')}
                  >
                    Edit
                  </Button>
                </Row>
              </Column>
            }
            templates={[
              (row) => (
                <Row gap={8} padding={[4, 4]}>
                  <Icon name={row.icon} size={16} tone="muted" />
                  <Text role="small" tone="secondary" weight={1} text={row.text} />
                  <Text role="small" tone="faint" text={row.time} />
                </Row>
              ),
              (row) => (
                <Row gap={6}>
                  <Icon name="corner-down-right" size={14} tone="faint" padding={[0, 0, 0, 12]} visible={row.isReply} />
                  <Column weight={1}>
                    <CommentCard row={row} onReply={reply} onMenu={commentMenu} onLink={follow} onFold={fold} />
                  </Column>
                </Row>
              ),
              (row) => (
                <Markdown
                  testTag="description"
                  selectable
                  padding={[0, 4]}
                  text={row.text}
                  onLink={itemHandler((_item: Item, href: string) => follow(href))}
                />
              ),
              (row) => (
                <Column gap={4} padding={[4, 4, 0, 4]}>
                  <Row gap={8} visible={row.isHeading}>
                    <Text role="micro" tone="muted" weight={1} text={row.heading} />
                    <Text role="small" tone="muted" visible={row.hasCount} text={row.count} />
                    <Segmented
                      testTag="activity-filter"
                      compact
                      visible={row.isActivity}
                      options={row.options}
                      selected={row.selected}
                      onSelect={itemHandler((_item: Item, i: number) => setFilter(FILTERS[i] ?? 'all'))}
                    />
                  </Row>
                  <Progress tone="success" visible={row.hasProgress} value={row.progress} />
                  <Text role="small" tone="faint" visible={row.isNote} text={row.note} />
                  <ListRow
                    visible={row.isRow}
                    icon={row.rowIcon}
                    title={row.rowTitle}
                    subtitle={row.rowSubtitle}
                    onPress={(item: Item) => item.open && openTicket(item.open)}
                  />
                  <Row gap={8} visible={row.hasButtons}>
                    <Button
                      testTag="all-subtasks"
                      small
                      kind="ghost"
                      visible={row.hasAll}
                      text={row.allText}
                      onPress={() => setAllSubs(true)}
                    />
                    <Button
                      testTag="add-subtask"
                      small
                      kind="ghost"
                      icon="plus"
                      visible={row.hasAdd}
                      onPress={() => void addSubtask()}
                    >
                      Add subtask
                    </Button>
                  </Row>
                </Column>
              ),
            ]}
            footer={
              <Show when={filter() !== 'comments' && hiddenChanges() > 0}>
                <Text role="small" tone="faint" padding={[8, 4]}>
                  {`${plural(hiddenChanges(), 'older change')} ${hiddenChanges() === 1 ? 'is' : 'are'} in the console`}
                </Text>
              </Show>
            }
          />
        )}
      </Show>
    </Page>
  )
}

/** The priority chip's tone: the most urgent configured priority (the last) is danger, the next warning. */
function priorityTone(priority: string, priorities: readonly string[]): 'neutral' | 'warning' | 'danger' {
  const i = priorities.indexOf(priority)
  const fromTop = i < 0 ? -1 : priorities.length - 1 - i
  return fromTop === 0 ? 'danger' : fromTop === 1 ? 'warning' : 'neutral'
}

/**
 * A comment (template 1; a reply is indented): the author with the agent's
 * color, the time, Reply, the body; a long one shows its start and "Show
 * more" (design §6.3).
 */
function CommentCard(props: {
  row: Bound<Item>
  onReply: (item: Item) => void
  onMenu: (item: Item) => void
  onLink: (href: string) => void
  onFold: (item: Item, open: boolean) => void
}) {
  const r = props.row
  return (
    <Card gap={6} onLongPress={(item: Item) => void props.onMenu(item)}>
      <Row gap={8}>
        <Icon name={r.icon} hue={r.hue} size={16} />
        <Text role="smallStrong" weight={1} text={r.who} />
        <Text role="small" tone="faint" text={r.time} />
        <Button small kind="ghost" visible={r.canReply} onPress={(item: Item) => props.onReply(item)}>
          Reply
        </Button>
      </Row>
      <Markdown
        dense
        selectable
        text={r.text}
        onLink={itemHandler((_item: Item, href: string) => props.onLink(href))}
      />
      <Button
        testTag="show-more"
        small
        kind="ghost"
        visible={r.folded}
        onPress={(item: Item) => props.onFold(item, true)}
      >
        Show more
      </Button>
      <Button
        testTag="show-less"
        small
        kind="ghost"
        visible={r.canFold}
        onPress={(item: Item) => props.onFold(item, false)}
      >
        Show less
      </Button>
    </Card>
  )
}

/** Done with open subtasks (design §6.5): the three ways out of the console. */
function DoneWarning(props: {
  ticket: Ticket
  busy: boolean
  onEach: (children: readonly Brief[], work: (child: Brief) => Promise<Ticket>) => Promise<void>
  onMoveAll: (children: readonly Brief[], status: string) => Promise<void>
  onShow: (t: Ticket) => boolean
}) {
  const warning = () => {
    const m = meta()
    return m ? doneWarning(props.ticket, m.done, m.canceled, m.columns) : null
  }
  const doneLabel = () => statusLabel(columns(), meta()?.done ?? '')
  const moveBack = async (back: string) => {
    const next = await moveTicket(props.ticket.id, back, undefined, props.ticket.status)
    if (next) props.onShow(next)
  }
  const closeAll = async (open: readonly Brief[]) => {
    const ok = await iii.ui.confirm({
      title: `Close ${plural(open.length, 'subtask')}?`,
      message: `They move to ${doneLabel()}. ${props.ticket.key} stays where it is.`,
      confirm: `Close ${plural(open.length, 'subtask')}`,
    })
    if (ok) await props.onMoveAll(open, meta()?.done ?? '')
  }
  const detachAll = async (open: readonly Brief[]) => {
    const ok = await iii.ui.confirm({
      title: `Detach ${plural(open.length, 'subtask')}?`,
      message: `They stop being subtasks of ${props.ticket.key} and stay on the board as tickets of their own.`,
      confirm: `Detach ${plural(open.length, 'subtask')}`,
    })
    if (ok) await props.onEach(open, (c) => kanban.update(c.id, { parent: null }))
  }
  return (
    <Show when={warning()}>
      {(w: () => { open: Brief[]; back: { id: string; label: string } | null }) => (
        <Column gap={8}>
          <StatusPanel
            testTag="done-warning"
            variant="warn"
            headline={`${doneLabel()} with ${plural(w().open.length, 'open subtask')}`}
            detail={`${props.ticket.key} is in ${doneLabel()} while ${w().open.length} of its ${props.ticket.progress.total} subtasks are not. Progress shows ${props.ticket.progress.done} of ${props.ticket.progress.total} because only the ${doneLabel()} column counts.`}
          />
          <Row gap={6} wrap>
            <Show when={w().back}>
              {(back: () => { id: string; label: string }) => (
                <Button testTag="move-back" small enabled={!props.busy} onPress={() => void moveBack(back().id)}>
                  {`Move back to ${back().label}`}
                </Button>
              )}
            </Show>
            <Button testTag="close-subtasks" small enabled={!props.busy} onPress={() => void closeAll(w().open)}>
              {`Close ${plural(w().open.length, 'subtask')}…`}
            </Button>
            <Button testTag="detach-subtasks" small enabled={!props.busy} onPress={() => void detachAll(w().open)}>
              {`Detach ${plural(w().open.length, 'subtask')}…`}
            </Button>
          </Row>
        </Column>
      )}
    </Show>
  )
}
