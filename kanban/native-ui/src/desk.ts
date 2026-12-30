/**
 * One open ticket: read once and then kept by the events it hears (it is
 * read whole again only when one was missed), its questions, its links, and
 * everything the person does to it. The pages draw it.
 */

import {
  batch,
  createEffect,
  createMemo,
  createSignal,
  iii,
  type JsonObject,
  type MenuAction,
  type NodeRef,
  on,
  onCleanup,
  onMount,
} from '@iii-dev/native-ui'
import { setMilestone, tell } from './actions'
import type { Who } from './activity'
import {
  type AskAnswer,
  type Brief,
  type ChangeEvent,
  type Criterion,
  kanban,
  type OpenAsk,
  type Outcome,
  openAsk,
  type Summary,
  type Ticket,
} from './api'
import { answersOf, EMPTY_PICK, endOf, endWords, forMe, type Pick } from './asks'
import { allRows, findRow, isOlder, subtaskStats, type WriteKind } from './board'
import { asksOf, isReady, scene, toldOf, workOf } from './derived'
import { type Around, follow } from './follow'
import { cut, last, mark, priorityLabel, shareText, statusLabel } from './format'
import { onward } from './ground'
import { type Item, ringItem, stepsSaid, type TicketLink, ticketItems, tieItems } from './items'
import { type LinkedTicket, TICKET_HREF } from './links'
import { faceHue } from './look'
import { pickDay } from './pages/day'
import { pick, pickAfter, pickAgent } from './pages/pick'
import { hueOfProject } from './progress'
import { every, followProject, projectAt, subject, when } from './pulse'
import { shared } from './read'
import { linesOf, mergeLines, subtaskDefaults } from './rules'
import { arrived, type Doubt, doubtOf } from './said'
import {
  agentOf,
  columns,
  complete,
  hasCode,
  lanes,
  meta,
  moveTicket,
  OFFLINE,
  onChange,
  online,
  projects,
  readable,
  releases,
  signed,
  summaryOf,
  switchBoard,
  toast,
  unsure,
  wrote,
} from './state'
import { answer, askerOf, type Given, givenAs, isPerson, writerOf } from './waiting'

/** One row per linked ticket, whichever side of the link it is on. */
function mergeLinks(mentions: readonly Summary[], mentionedBy: readonly Summary[]): TicketLink[] {
  const rows = new Map<string, TicketLink>()
  for (const t of mentions) rows.set(t.id, { ticket: t, relation: 'mentioned here' })
  for (const t of mentionedBy) rows.set(t.id, { ticket: t, relation: rows.has(t.id) ? 'both ways' : 'mentions this' })
  return [...rows.values()]
}

const ARRIVED = 'Your comment arrived'

/**
 * What is being written on each ticket. It is the ticket's, not the page's: another ticket, or a page on top, keeps
 * what was typed, and the ticket opened again while its comment is on the way shows it going, so one goes at a time.
 */
const fields = new Map<string, ReturnType<typeof newField>>()
function newField() {
  const [draft, setDraft] = createSignal('')
  const [sending, setSending] = createSignal(false)
  /** The comment nobody answered for, and the field as it was sent. */
  const doubt = null as (Doubt & { sent: string }) | null
  return { draft, setDraft, sending, setSending, doubt }
}
function fieldOf(key: string) {
  const field = fields.get(key) ?? newField()
  fields.set(key, field)
  return field
}

/** A question of the ticket: to answer, or over since the person has it on screen. */
export interface Question {
  ask: OpenAsk
  who: string
  /** How it ended; null while it waits. */
  ended: string | null
  /** The answer is on the ticket, and the agent didn't get it. */
  unheard: boolean
  /** Words the person had for it, once it is over with another answer. */
  kept: string
}

/** An event that may change what cites what. */
const cites = ({ event, activity }: ChangeEvent) =>
  event !== 'ticket.moved' &&
  (!activity?.changes.length || activity.changes.some((c) => c.field === 'title' || c.field === 'description'))

/** What the person answered here, and how that ended the question. */
interface Answered extends Given {
  outcome: Outcome
}

export type Desk = ReturnType<typeof createDesk>

/** What the person wrote and isn't saved yet, by ticket and field, over what was there as they began. */
const unsaved = new Map<string, { was: string; text: string }>()

/** Things that are met stop being it, and the proof somebody gave for each goes: the person says whether that is meant. */
const losesProof = (of: readonly Criterion[]): Promise<boolean> => {
  const [one] = of
  const proofs = of.map((c) => c.proof?.text).join('; ')
  return iii.ui.confirm({
    title: of.length > 1 ? 'Take them back?' : 'Take it back?',
    message:
      of.length > 1
        ? `${of.length} things aren't met any more, and their proofs go: ${cut(proofs, 200)}.`
        : `${cut(one.text, 120)}. It isn't met any more, and its proof goes: ${proofs}.`,
    confirm: of.length > 1 ? 'Take them back' : 'Take it back',
  })
}

/** `alone`: the page has no root under it, so it reads what the root would have, and what it opens stays in its tab. */
export function createDesk(key: string, alone: () => boolean = () => false) {
  const [ticket, setTicket] = createSignal<Ticket | null>(null)
  const [error, setError] = createSignal<string | null>(null)
  const [allLinks, setLinks] = createSignal<TicketLink[]>([])
  const [parentRead, setParentRead] = createSignal<Ticket | null>(null)
  const [replyTo, setReplyTo] = createSignal<{ id: string; who: string } | null>(null)
  const field = fieldOf(key)
  const { draft, setDraft, sending, setSending } = field
  const [busy, setBusy] = createSignal(0)
  const [allSubtasks, setAllSubtasks] = createSignal(false)
  /** Long comments shown whole, and changes listed one by one. */
  const [expanded, setExpanded] = createSignal<ReadonlySet<string>>(new Set<string>())
  const [unfolded, setUnfolded] = createSignal<ReadonlySet<string>>(new Set<string>())
  /** What the person has chosen in each question so far. */
  const [picks, setPicks] = createSignal<ReadonlyMap<string, readonly Pick[]>>(new Map<string, readonly Pick[]>())
  /** The questions that waited while the ticket was on screen, and what the person answered here. */
  const [met, setMet] = createSignal<ReadonlySet<string>>(new Set<string>())
  const [answered, setAnswered] = createSignal<ReadonlyMap<string, Answered>>(new Map<string, Answered>())
  const timers = new Map<string, number>()
  let composer: NodeRef | undefined
  let gone = false
  onCleanup(() => {
    gone = true
    for (const timer of timers.values()) clearTimeout(timer)
  })

  // ── Reading ───────────────────────────────────────────────────────────────

  /** Shows `next` unless it is another ticket's or older than what is shown (an event can land first). */
  const show = (next: Ticket): void => {
    const shown = ticket()
    if (shown) {
      const [at, shownAt] = [Date.parse(next.updated_at), Date.parse(shown.updated_at)]
      if (next.id !== shown.id || at < shownAt || (at === shownAt && next.activity_total < shown.activity_total)) return
    }
    // What names its columns, its people and its project is of the board it is on: a link or a widget can lead to the other.
    if (!shown) void switchBoard(next.board ?? 'local')
    setTicket(next)
    setError(null)
  }

  /** A write's answer, which doesn't say who waits for the ticket: only one that is read does. */
  const showWritten = (next: Ticket): void => {
    const { waited_by = null, waited_more = 0 } = ticket() ?? {}
    show(next.waited_by ? next : { ...next, waited_by, waited_more })
  }

  /** What is heard while a ticket is read, with whether it was late: the worker may have answered before it. */
  let meanwhile: [event: ChangeEvent, late: boolean][] = []
  let reading = 0
  /** A ticket as the worker has it, and what it did since. */
  const fetch = async (id: string): Promise<Ticket> => {
    const from = meanwhile.length
    reading += 1
    try {
      let t = await kanban.ticket(id)
      for (const [event, late] of meanwhile.slice(from)) {
        const { ticket: next, missing } = follow(t, event, around(), late)
        t = next
        if (missing) soon('self', () => read(true))
      }
      return t
    } finally {
      reading -= 1
      if (!reading) meanwhile = []
    }
  }

  let asked = 0
  /** Reads the ticket; a `quiet` read keeps what is shown when it fails. */
  const read = async (quiet = false) => {
    const ask = ++asked
    try {
      const next = await fetch(ticket()?.id ?? key)
      if (ask === asked && !gone) show(next)
    } catch (err) {
      if (ask === asked && !gone && (!quiet || !ticket())) setError(readable(err))
    }
  }

  let linksAsked = 0
  const readLinks = async () => {
    const ask = ++linksAsked
    try {
      const { mentions, mentioned_by } = await kanban.links(ticket()?.id ?? key)
      if (ask === linksAsked) setLinks(mergeLinks(mentions, mentioned_by))
    } catch {
      // An older worker has no links: nothing is tied to it.
    }
  }

  let parentAsked = 0
  /** How far a parent is, where the board doesn't hold every subtask. */
  const readParent = async () => {
    const id = ticket()?.parent_id
    const ask = ++parentAsked
    if (!id || complete()) return setParentRead(null)
    try {
      const parent = await fetch(id)
      if (ask === parentAsked) setParentRead(parent)
    } catch {
      // The strip says whose subtask it is without it.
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
  const again = () => {
    void read(true)
    void readLinks()
  }

  onMount(() => {
    void read()
    void readLinks()
  })
  const parentId = createMemo(() => ticket()?.parent_id)
  createEffect(on(parentId, () => void readParent()))
  // The engine back, or the page: what was said meanwhile is lost; read again.
  createEffect(
    on(
      () => iii.env.online && iii.env.visible,
      (now, before) => {
        if (now && before === false) again()
      },
    ),
  )

  const around = (): Around => ({
    done: meta()?.done ?? '',
    canceled: meta()?.canceled ?? null,
    stages: scene().stages,
    card: (id) => findRow(lanes(), id),
  })

  onCleanup(
    onChange((event, late) => {
      const own = ticket()
      const s = event.ticket
      if (!s) return soon('self', () => read(true))
      if (reading) meanwhile.push([event, late])
      // Not read yet: the read on its way may have been answered before this.
      if (!own) {
        if (s.key.toLowerCase() === key.toLowerCase()) soon('self', () => read(true))
        return
      }
      const { ticket: next, missing } = follow(own, event, around(), late)
      if (next !== own) setTicket(next)
      if (missing) soon('self', () => read(true))
      const parent = parentRead()
      if (parent) setParentRead(follow(parent, event, around(), late).ticket)
      // A ticket outside the rows on the board is known from this list alone.
      const known = allLinks().find((l) => l.ticket.id === s.id)?.ticket
      if (known && !late && !isOlder(s, known))
        setLinks(allLinks().map((l) => (l.ticket.id === s.id ? { ...l, ticket: s } : l)))
      if (cites(event)) soon('links', readLinks, 500)
    }),
  )

  // ── What is drawn ─────────────────────────────────────────────────────────

  const deleted = () => !!ticket()?.deleted_at
  const editable = () => !!ticket() && !deleted() && online() && busy() === 0
  const asker: Who['asker'] = (author, owner = null) => askerOf({ author, owner }, ticket()?.assignee)
  const who: Who = {
    name: writerOf,
    hue: (id) => {
      const agent = agentOf(id) ?? agentOf(ticket()?.assignee)
      return faceHue(agent?.name ?? id, agent?.color)
    },
    asker,
    person: isPerson,
  }

  /** The tickets the text may link to: the ones the worker says it mentions or is mentioned by. */
  const linked = createMemo<LinkedTicket[]>(() =>
    allLinks().map(({ ticket: t }) => ({ key: t.key, title: t.title, status: statusLabel(columns(), t.status) })),
  )
  /** Without the parent, the subtasks and what comes before or after it, which have their places. */
  const links = createMemo(() => {
    const t = ticket()
    if (!t) return []
    const placed = new Set([t.parent_id, ...[...t.children, ...t.after, ...(t.waited_by ?? [])].map((x) => x.id)])
    return allLinks().filter((l) => !placed.has(l.ticket.id))
  })
  const ties = createMemo((before: Item[]) => {
    const t = ticket()
    return shared(before, t ? tieItems(t, scene().stages, columns(), editable()) : [])
  }, [])
  /** `2 of 5` of the parent's subtasks, or nothing. */
  const parentProgress = createMemo(() => {
    const id = ticket()?.parent_id
    const m = meta()
    if (!id || !m) return ''
    const read = parentRead()
    const p =
      read?.id === id
        ? read.progress
        : complete()
          ? subtaskStats(allRows(lanes()), m.done, m.canceled).get(id)
          : undefined
    return p?.total ? `${p.done} of ${p.total}` : ''
  })

  // ── What it is part of ────────────────────────────────────────────────────

  const projectId = createMemo(() => ticket()?.project_id ?? '')
  // How its milestones go: said by the worker for the whole project.
  createEffect(() => {
    const id = projectId()
    // With no root, it also says who works on it, what waits, and what day it is.
    if (alone() ? ticket() : id && ticket()?.milestone_ids.length && id !== subject()) followProject(id || every())
  })
  const said = createMemo(() => {
    const t = ticket()
    if (!t) return null
    return alone() ? toldOf(t) : { ready: isReady(t.id), work: workOf(t.id) }
  })
  const hue = () => hueOfProject(projectAt(projectId()))
  const milestones = createMemo(() => {
    const ids = ticket()?.milestone_ids ?? []
    return projectAt(projectId())?.milestones.filter((m) => ids.includes(m.id)) ?? []
  })
  const steps = createMemo(() => {
    const t = ticket()
    return t ? stepsSaid(t, !!asksOf().get(t.id)?.length || t.open_questions > 0, when()) : []
  })

  const ring = createMemo(() => {
    const t = ticket()
    return t ? ringItem(t, steps(), hue()) : null
  })

  /** `aside`: a side of the page shows what it is part of. */
  const items = (aside: boolean, wide: boolean): Item[] => {
    const t = ticket()
    const m = meta()
    if (!t) return []
    return ticketItems({
      ticket: t,
      columns: columns(),
      stages: scene().stages,
      done: m?.done ?? '',
      canceled: m?.canceled ?? null,
      who,
      linked: linked(),
      links: aside ? [] : links(),
      ties: aside ? [] : ties(),
      steps: aside ? [] : steps(),
      milestones: aside ? [] : milestones(),
      ring: aside ? null : ring(),
      hue: hue(),
      when: when(),
      wide,
      expanded: expanded(),
      unfolded: unfolded(),
      allSubtasks: allSubtasks(),
      editable: editable(),
    })
  }

  const flip = (set: ReadonlySet<string>, id: string) => {
    const next = new Set(set)
    if (!next.delete(id)) next.add(id)
    return next
  }

  // ── Questions ─────────────────────────────────────────────────────────────

  const questions = createMemo((): Question[] => {
    const t = ticket()
    if (!t || t.deleted_at) return []
    const out: Question[] = []
    for (const c of t.comments) {
      const ask = openAsk(c, t.id)
      if (!ask || !forMe(ask)) continue
      const reply = t.comments.find((r) => r.parent_id === c.id && r.answer)
      const mine = answered().get(c.id)
      if (reply?.answer && !met().has(c.id)) continue
      // An answer nobody knew about, that arrived in the end.
      const landed = reply?.answer && givenAs(ask, reply.answer)
      const ended = mine
        ? endOf(mine.outcome, 'You', mine.answers && mine.said)
        : reply?.answer
          ? endWords(reply.answer, landed ? 'You' : who.name(reply.author, reply.owner))
          : null
      // Words that are in the answer it got are not left over.
      const used = ((mine ?? landed)?.answers ?? []).map((a) => a.other)
      const words = (picks().get(c.id) ?? []).map((p) => p.other.trim()).filter((w) => w && !used.includes(w))
      out.push({
        ask,
        who: asker(ask.author),
        ended,
        unheard: (mine?.outcome ?? reply?.answer?.outcome) === 'not_delivered',
        kept: ended === null ? '' : words.join('\n\n'),
      })
    }
    return out
  })
  // One that goes while it is on screen says how it went, in its own place.
  createEffect(() => {
    const open = questions().filter((q) => q.ended === null && !met().has(q.ask.id))
    if (open.length) setMet(new Set([...met(), ...open.map((q) => q.ask.id)]))
  })

  const picksOf = (ask: OpenAsk) => picks().get(ask.id) ?? []
  const setPick = (ask: OpenAsk, i: number, change: Partial<Pick>) => {
    const next = ask.items.map((_, at) => picksOf(ask)[at] ?? EMPTY_PICK)
    next[i] = { ...next[i], ...change }
    setPicks(new Map(picks()).set(ask.id, next))
  }
  const dropPicks = (id: string) => {
    const next = new Map(picks())
    next.delete(id)
    setPicks(next)
  }
  const say = async (ask: OpenAsk, answers: AskAnswer[] | null, said: string) => {
    const t = ticket()
    if (!t) return
    const end = await answer(ask, t.key, answers, said, () => !gone && ticket()?.id === ask.ticket_id)
    // Refused, or nobody knows: it may be over already, and no event said so here.
    if (!end) return soon('self', () => read(true))
    batch(() => {
      setAnswered(new Map(answered()).set(ask.id, { outcome: end.outcome, ...end.given }))
      // The one that arrived can be one before this: what was written since is still the person's.
      if (end.given.answers === answers) dropPicks(ask.id)
    })
  }
  /** What was typed for a question that ended meanwhile goes to the comment, after what is there. */
  const keepWords = (q: Question) => {
    setDraft([draft().trimEnd(), q.kept].filter(Boolean).join('\n\n'))
    dropPicks(q.ask.id)
    if (composer) iii.ui.focus(composer)
  }

  // ── Writing ───────────────────────────────────────────────────────────────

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
        showWritten(next)
      }
      return !!next
    } catch (err) {
      toast(
        unsure(err) ? `It isn't known whether it was saved. ${readable(err)}` : `${failure}: ${readable(err)}`,
        'error',
      )
      void read(true)
      return false
    } finally {
      setBusy((b) => b - 1)
    }
  }
  const patch = async (changes: JsonObject): Promise<boolean> => {
    const t = ticket()
    if (!t) return false
    // It can go while the person is choosing.
    if (!t.deleted_at) return save(() => kanban.update(t.id, changes))
    toast(`Nothing changed: ${t.key} was deleted`)
    return false
  }

  /** Writes on other tickets (subtasks), one after the other, until one fails. */
  const onChildren = async (children: readonly Brief[], work: (child: Brief) => Promise<boolean>) => {
    if (!online()) return toast(OFFLINE, 'error')
    setBusy((b) => b + 1)
    try {
      for (const { id } of children) {
        // One that went, or is another ticket's by now, is left as it is.
        const child = ticket()?.children.find((c) => c.id === id)
        if (child && !(await work(child))) break
      }
    } catch (err) {
      toast(readable(err), 'error')
    } finally {
      setBusy((b) => b - 1)
      void read(true)
    }
  }
  const detachAll = (children: readonly Brief[]) =>
    onChildren(children, async (child) => {
      wrote(await kanban.update(child.id, { parent: null }))
      return true
    })
  const moveAll = (children: readonly Brief[], status: string) =>
    onChildren(children, async (child) => !!(await moveTicket(child.id, status, undefined, child.status)))
  const move = async (status: string) => {
    const t = ticket()
    const next = t && (await moveTicket(t.id, status, undefined, t.status))
    if (next) showWritten(next)
  }

  const changeStatus = async (anchor: NodeRef | null) => {
    const t = ticket()
    if (!t) return
    const cols = columns()
    const choice = await iii.ui.actionMenu(anchor, {
      title: `Move ${t.key} to`,
      actions: cols.map((c) => ({ label: c.label, ...mark(c.id === t.status) })),
    })
    const column = cols[choice]
    if (column && column.id !== t.status && editable()) await move(column.id)
  }

  const changePriority = async (anchor: NodeRef | null) => {
    const t = ticket()
    const priorities = meta()?.priorities ?? []
    if (!t) return
    const values = priorities.includes(t.priority) ? priorities : [...priorities, t.priority]
    const choice = await iii.ui.actionMenu(anchor, {
      title: 'Priority',
      actions: values.map((p) => ({ label: priorityLabel(p), ...mark(p === t.priority) })),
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

  const changeMilestones = async () => {
    const t = ticket()
    // The ticket as it is when its turn to be written comes.
    if (t && (await setMilestone([summaryOf(t)], () => summaryOf(ticket() ?? t)))) void read(true)
  }

  const changeDue = async () => {
    const t = ticket()
    const day = t && (await pickDay(`${t.key} is due`, t.due_at))
    if (t && day !== undefined && day !== t.due_at) await patch({ due_at: day })
  }

  /**
   * The ticket as it is after the person wrote for a while. Null when it can't be read, and that is said: with what was
   * here before, theirs could go over somebody else's without a word.
   */
  const latest = async (): Promise<Ticket | null> => {
    try {
      const next = await fetch(ticket()?.id ?? key)
      show(next)
      return next
    } catch (err) {
      const kept = 'Your words are kept for the next try'
      toast(
        `Nothing was saved: it couldn't be checked whether it changed meanwhile. ${kept}. ${readable(err)}`,
        'error',
      )
      return null
    }
  }

  /**
   * What done means, a line for each: a line left as it was keeps its proof, and what somebody else did to the list
   * while the person wrote stays done.
   */
  const editMeans = async () => {
    const t = ticket()
    if (!online()) return toast(OFFLINE, 'error')
    if (!t || !editable()) return
    const slot = `${t.id}/criteria`
    const before = unsaved.get(slot)
    const was = before?.was ?? t.criteria.map((c) => c.text).join('\n')
    let text = before?.text ?? was
    for (;;) {
      const said = await iii.nav.push<{ text: string }>('text', {
        title: 'What done means',
        initial: text,
        multiline: true,
        plain: true,
        placeholder: 'One thing that has to be true on each line',
      })
      if (typeof said?.text !== 'string') break
      text = said.text
      const [from, mine] = [linesOf(was), linesOf(text)]
      if (mine.join('\n') === from.join('\n')) break
      unsaved.set(slot, { was, text })
      const now = await latest()
      if (!now) return
      const lines = now.criteria.map((c) => c.text)
      const criteria = mergeLines(from, mine, lines)
      if (criteria.join('\n') === lines.join('\n')) break
      const kept = new Set(criteria.map((c) => c.toLowerCase()))
      const go = now.criteria.filter((c) => c.met && c.proof && !kept.has(c.text.toLowerCase()))
      if (go.length && !(await losesProof(go))) continue
      if (await patch({ criteria })) break
      return
    }
    unsaved.delete(slot)
  }

  /** The person says a thing is met, or takes it back: the proof somebody gave for it goes then. */
  const meet = async (id: string, met: boolean): Promise<void> => {
    const t = ticket()
    const c = t?.criteria.find((x) => x.id === id)
    if (!t || !c || c.met === met) return
    if (!online()) return toast(OFFLINE, 'error')
    if (!met && c.proof && !(await losesProof([c]))) return
    setBusy((b) => b + 1)
    try {
      await kanban.criterion(t.id, id, met)
    } catch (err) {
      toast(`Couldn't save: ${readable(err)}`, 'error')
    } finally {
      setBusy((b) => b - 1)
      await read(true)
    }
  }

  /** A slot of the sentence of its state. */
  const change = (slot: string, anchor: NodeRef | null) =>
    tell(() => {
      if (!online()) return toast(OFFLINE, 'error')
      if (!editable()) return
      if (slot === 'status') return changeStatus(anchor)
      if (slot === 'priority') return changePriority(anchor)
      if (slot === 'who') return changeAssignee()
      if (slot === 'milestones') return changeMilestones()
      if (slot === 'due') return changeDue()
      return changeFacet(slot === 'project' ? 'project' : 'release')
    })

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

  /** What it comes after, all of it chosen at once. The picker saves it: a refusal is said there. */
  const addAfter = async () => {
    const t = ticket()
    if (t && (await pickAfter(t))) void read(true)
  }
  const afterMenu = async (id: string) => {
    const tie = ticket()?.after.find((a) => a.id === id)
    if (!tie) return
    const words = `After ${tie.key}`
    const choice = await iii.ui.actionMenu(null, {
      title: words,
      subtitle: tie.title,
      actions: [{ label: `Remove “${words}”`, icon: 'x', destructive: true }],
    })
    if (choice === 0) await patch({ remove_after: [id] })
  }

  const edit = async (field: 'title' | 'description') => {
    const t = ticket()
    if (!online()) return toast(OFFLINE, 'error')
    if (!t || !editable()) return
    const slot = `${t.id}/${field}`
    const before = unsaved.get(slot)
    let was = before?.was ?? t[field]
    let text = before?.text ?? was
    editor: for (;;) {
      const result = await iii.nav.push<{ text: string }>('text', {
        title: field === 'title' ? 'Edit title' : 'Edit description',
        initial: text,
        multiline: field === 'description',
      })
      if (typeof result?.text !== 'string') break
      text = field === 'title' ? result.text.trim() : result.text
      if ((!text && field === 'title') || text === was) break
      unsaved.set(slot, { was, text })
      for (;;) {
        const now = await latest()
        if (!now) return
        if (text === now[field]) break editor
        // Written by somebody else since: whose stays is the person's to say, and what they wrote is still there.
        const stays = now[field] === was ? 'mine' : await whose(field, now)
        if (stays === 'theirs') break editor
        was = now[field]
        if (stays === 'neither') continue editor
        const end = await saveOver(field, now, text)
        if (end === 'saved') break editor
        if (end === 'failed') return
      }
    }
    unsaved.delete(slot)
  }

  /** Somebody else changed the text the person was writing: which of the two stays. Dismissed, what was written isn't lost. */
  const whose = async (field: 'title' | 'description', now: Ticket): Promise<'mine' | 'theirs' | 'neither'> => {
    const change = last(now.activity.filter((a) => a.changes.some((c) => c.field === field)))
    const choice = await iii.ui.actionMenu(null, {
      title: `${change ? signed(change.actor, change.owner) : 'Somebody'} changed the ${field} while you were writing`,
      subtitle: cut(now[field], 300) || '(empty)',
      actions: [
        { label: 'Save mine over theirs', icon: 'check' },
        { label: 'Go on editing mine', icon: 'pencil' },
        { label: 'Drop mine, keep theirs', icon: 'x', destructive: true },
      ],
    })
    return choice === 0 ? 'mine' : choice === 2 ? 'theirs' : 'neither'
  }

  /** Saves a text in the place of the one `now` has, unless that changed since. */
  const saveOver = async (
    field: 'title' | 'description',
    now: Ticket,
    text: string,
  ): Promise<'saved' | 'changed' | 'failed'> => {
    // It can go while the person is writing.
    if (now.deleted_at) {
      toast(`Nothing changed: ${now.key} was deleted`)
      return 'failed'
    }
    let end: 'changed' | 'failed' = 'failed'
    const saved = await save(async () => {
      try {
        return await kanban.update(now.id, { [field]: text, if_unchanged_since: now.updated_at })
      } catch (err) {
        if (!hasCode(err, 'EDIT_CONFLICT')) throw err
        end = 'changed'
        return null
      }
    })
    return saved ? 'saved' : end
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
    const child = picked?.value
    if (!child) return
    // The answer is the subtask: this ticket is read again for its list.
    if (await save(() => kanban.update(child, { parent: t.key }))) void read(true)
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

  /** `first`: what the page adds before the ticket's own. */
  const menu = async (anchor: NodeRef | null, first: [MenuAction, () => unknown][] = []) => {
    const t = ticket()
    if (!t) return
    const entries: [MenuAction, () => unknown][] = [...first]
    if (!t.deleted_at) {
      entries.push([{ label: 'Edit title', icon: 'pencil' }, () => edit('title')])
      entries.push([{ label: 'Edit description', icon: 'pencil' }, () => edit('description')])
      entries.push([{ label: 'What done means…', icon: 'list-checks' }, editMeans])
      if (t.project_id) entries.push([{ label: 'Milestones…', icon: 'milestone' }, changeMilestones])
      entries.push([{ label: 'Due date…', icon: 'calendar' }, changeDue])
      if (!t.parent_id) {
        entries.push([{ label: 'Add subtask', icon: 'circle-plus' }, addSubtask])
        entries.push([{ label: 'Add existing ticket…', icon: 'list-tree' }, addExisting])
      }
      if (t.parent) entries.push([{ label: `Detach from ${t.parent.key}`, icon: 'list-tree' }, detach])
      else if (!t.children.length) entries.push([{ label: 'Set parent…', icon: 'list-tree' }, setParent])
    }
    entries.push([
      { label: 'Copy key', icon: 'copy' },
      async () => {
        await iii.clipboard.writeText(t.key)
        toast(`Copied ${t.key}`)
      },
    ])
    entries.push([
      { label: 'Share', icon: 'share-2' },
      () => iii.share({ text: shareText(t.key, t.title), title: t.key }),
    ])
    entries.push([{ label: 'Refresh', icon: 'refresh-cw' }, () => Promise.all([read(), readLinks()])])
    entries.push(
      t.deleted_at
        ? [{ label: 'Restore ticket…', icon: 'rotate-ccw' }, toggleDeleted]
        : [{ label: 'Delete ticket', icon: 'trash', destructive: true }, toggleDeleted],
    )
    const choice = await iii.ui.actionMenu(anchor, {
      title: t.key,
      subtitle: t.title,
      actions: entries.map(([action]) => action),
    })
    await tell(() => entries[choice]?.[1]())
  }

  // ── The conversation ──────────────────────────────────────────────────────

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
    else if (choice >= 0)
      await tell(async () => {
        await iii.clipboard.writeText(body)
        toast('Copied the comment')
      })
  }

  /** The comment that was sent is on the ticket: it leaves the field, and what was typed meanwhile stays. */
  const settled = () => {
    const sent = field.doubt
    if (!sent) return
    field.doubt = null
    if (replyTo()?.id === sent.parent) setReplyTo(null)
    if (draft().startsWith(sent.sent)) setDraft(draft().slice(sent.sent.length).trimStart())
  }
  /** Whether `t` has the comment nobody knew about. */
  const heard = (t: Ticket): boolean => {
    if (!field.doubt || !arrived(t, field.doubt)) return false
    settled()
    return true
  }
  // It may land long after it was given up on, by an event or a later read.
  createEffect(
    on(ticket, (t) => {
      if (t && !sending() && heard(t)) toast(ARRIVED, 'success')
    }),
  )

  const send = async () => {
    const t = ticket()
    let sent = draft()
    if (!t || !sent.trim() || sending()) return
    if (!online()) return toast(OFFLINE, 'error')
    const parent = replyTo()?.id ?? null
    let earlier = field.doubt
    setSending(true)
    try {
      // The one before may have landed since: it isn't sent twice.
      if (earlier) {
        const now = await fetch(t.id)
        const landed = heard(now)
        show(now)
        // It leaves the field, and what was written after it goes now.
        if (landed) {
          earlier = null
          sent = draft()
          if (!sent.trim()) return toast(ARRIVED, 'success')
        }
      }
      const body = sent.trim()
      field.doubt = { sent, ...doubtOf(ticket() ?? t, body, parent) }
      const next = await kanban.comment(t.id, body, parent)
      settled()
      wrote(next)
      showWritten(next)
    } catch (err) {
      if (!unsure(err)) {
        field.doubt = earlier
        return toast(`Couldn't send the comment: ${readable(err)}`, 'error')
      }
      // The engine didn't say whether it arrived: the conversation does, now or when it lands.
      const next = await fetch(t.id).catch(() => null)
      const landed = heard(next ?? ticket() ?? t)
      if (next) show(next)
      if (!landed) toast("It isn't known whether your comment arrived. What you wrote is still here.", 'error')
    } finally {
      setSending(false)
    }
  }

  const open = (to: string) => void iii.nav.push('ticket', { key: to, ...onward(alone()) })
  /** Its project, or the one of its milestones that was touched, on a page of this tab. */
  const openProject = (milestone?: string) => {
    if (projectId())
      void iii.nav.push('project', { project: projectId(), ...(milestone && { milestone }), ...onward(true) })
  }

  const openLink = (href: string) => {
    if (href.startsWith(TICKET_HREF)) {
      const to = href.slice(TICKET_HREF.length)
      if (linked().some((l) => l.key === to)) open(to)
      else toast("This link can't be opened here")
    } else if (/^(https?:\/\/|mailto:)/i.test(href) && !/^https?:\/\/[^/?#]*@/i.test(href)) {
      // A web address with a user name or password in it (https://user:pw@host) is refused: it hides where it goes.
      iii.openUrl(href).catch((err: unknown) => toast(readable(err), 'error'))
    } else toast("This link can't be opened here")
  }

  return {
    key,
    ticket,
    error,
    read,
    again: () => Promise.all([read(true), readLinks()]),
    deleted,
    editable,
    free: () => online() && busy() === 0,
    who,
    links,
    ties,
    parentProgress,
    items,
    ring,
    steps,
    milestones,
    hue,
    said,
    alone,
    open,
    openProject,
    meet,
    editMeans,
    showSubtasks: () => setAllSubtasks(true),
    toggleComment: (id: string) => setExpanded(flip(expanded(), id)),
    toggleRun: (id: string) => setUnfolded(flip(unfolded(), id)),
    /** Changes the worker keeps and this read didn't bring. */
    hiddenChanges: () => {
      const t = ticket()
      return t ? Math.max(0, t.activity_total - t.activity.length) : 0
    },
    questions,
    picksOf,
    setPick,
    answerWith: (ask: OpenAsk, i: number, pick: Pick) =>
      say(
        ask,
        answersOf(
          ask.items,
          ask.items.map((_, at) => (at === i ? pick : undefined)),
        ),
        cut(pick.other.trim() || pick.options.join(', '), 60),
      ),
    sendPicks: (ask: OpenAsk) => {
      const answers = answersOf(ask.items, picksOf(ask))
      const given = answers.filter((a) => !a.skipped)
      const words = given.map((a) => a.other ?? a.choice ?? (a.choices ?? []).join(', '))
      return say(ask, answers, cut(words.join('; '), 60))
    },
    letDecide: (ask: OpenAsk) => say(ask, null, 'let it decide'),
    keepWords,
    move,
    moveAll,
    detachAll,
    change,
    addLabel,
    labelMenu,
    addAfter,
    afterMenu,
    edit,
    addSubtask,
    toggleDeleted,
    menu,
    draft,
    setDraft,
    sending,
    send,
    replyTo,
    cancelReply: () => setReplyTo(null),
    reply,
    commentMenu,
    setComposer: (node: NodeRef) => {
      composer = node
    },
    openLink,
  }
}
