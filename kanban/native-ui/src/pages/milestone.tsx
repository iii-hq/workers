/**
 * A milestone, new or to change, a modal card: its name, what is true when it
 * is over, the day it is due and the one it comes after. Leaves through
 * `nav.pop({id})`.
 */

import {
  Button,
  Column,
  createSignal,
  iii,
  type JsonObject,
  ListRow,
  type NodeRef,
  onMount,
  Page,
  Scroll,
  Show,
  Text,
  TextField,
  usePage,
} from '@iii-dev/native-ui'
import { kanban } from '../api'
import { dateOf, dayOf, isoOf } from '../days'
import { cut, mark } from '../format'
import { writeMilestone } from '../milestones'
import { when } from '../pulse'
import { milestoneOf, milestones, online, projectOf, readable, toast } from '../state'
import { pickDay } from './day'

/** Characters a name has at most (kanban/src/milestones.rs `MAX_NAME_CHARS`). */
const LONGEST = 120

export function MilestonePage(props: { params: JsonObject }) {
  const page = usePage()
  const project = String(props.params.project ?? '')
  const was = milestoneOf(String(props.params.id ?? ''))
  const others = () => milestones().filter((m) => m.project_id === project && m.id !== was?.id)
  /** The one before it now, or the last one. */
  const before = others()
    .filter((m) => !was || m.n < was.n)
    .pop()?.id
  const dueWas = was?.due ? isoOf(when().calendar.endsAt(was.due)) : null

  const [name, setName] = createSignal(was?.name ?? '')
  /** Null until what it says now is known: it isn't written over with nothing. */
  const [text, setText] = createSignal<string | null>(was ? null : '')
  const [textWas, setTextWas] = createSignal('')
  const [due, setDue] = createSignal(dueWas)
  const [after, setAfter] = createSignal<string | null>(before ?? null)
  const [saving, setSaving] = createSignal(false)
  let place: NodeRef | undefined

  onMount(async () => {
    if (!was) return
    try {
      const said = await kanban.milestoneText(was.id)
      setTextWas(said)
      setText(said)
    } catch (err) {
      toast(`Couldn't read what it says: ${readable(err)}`, 'error')
    }
  })

  const long = () => [...name().trim()].length > LONGEST
  const ready = () => online() && !!name().trim() && !long() && !saving()
  const dueWords = () => {
    const day = dayOf(due())
    return day === null ? 'No date' : dateOf(day, when().today)
  }

  const chooseDue = async () => {
    const day = await pickDay('Due', due())
    if (day !== undefined) setDue(day)
  }
  const chooseAfter = async () => {
    const list = others()
    const choice = await iii.ui.actionMenu(place ?? null, {
      title: 'It comes after',
      actions: [
        { label: 'None, it is the first', ...mark(after() === null) },
        ...list.map((m) => ({ label: cut(m.name, 60), ...mark(m.id === after()) })),
      ],
    })
    if (choice >= 0) setAfter(list[choice - 1]?.id ?? null)
  }

  const save = async () => {
    if (!ready()) return
    setSaving(true)
    const said = text()
    const moved = after() !== (before ?? null)
    try {
      if (was) {
        await writeMilestone('update', {
          milestone: was.id,
          ...(name().trim() !== was.name && { name: name().trim() }),
          ...(said !== null && said.trim() !== textWas() && { description: said.trim() }),
          ...(due() !== dueWas && { target_at: due() }),
          ...(moved && { order: others().findIndex((m) => m.id === after()) + 2 }),
        })
        page.pop({ id: was.id })
      } else {
        const made = await writeMilestone('create', {
          project,
          name: name().trim(),
          ...(said?.trim() && { description: said.trim() }),
          ...(due() && { target_at: due() }),
          ...(moved && { after: after() }),
        })
        page.pop(typeof made.id === 'string' ? { id: made.id } : null)
      }
    } catch (err) {
      toast(`Couldn't save the milestone: ${readable(err)}`, 'error')
    } finally {
      setSaving(false)
    }
  }

  return (
    <Page
      testTag="milestone-page"
      title={was ? 'Milestone' : 'New milestone'}
      subtitle={projectOf(project)?.name ?? null}
      bottom={
        <Button
          testTag="save-milestone"
          kind="primary"
          padding={[8, 12]}
          loading={saving()}
          enabled={ready()}
          onPress={() => void save()}
        >
          {was ? 'Save' : 'Create milestone'}
        </Button>
      }
    >
      <Scroll>
        <Column gap={12} padding={[8, 12]}>
          <TextField
            testTag="milestone-name"
            label="Name"
            value={name()}
            onChange={setName}
            onSubmit={() => void save()}
            autofocus={!was}
            imeAction="done"
            placeholder="What will be true when it is over"
          />
          <Show when={long()}>
            <Text testTag="milestone-long" role="small" tone="danger">
              {`A name has at most ${LONGEST} characters: put the rest below.`}
            </Text>
          </Show>
          <TextField
            testTag="milestone-text"
            label="What it is about"
            value={text() ?? ''}
            enabled={text() !== null}
            onChange={setText}
            lines={3}
            placeholder="A few words, if the name isn't enough"
          />
          <ListRow
            testTag="milestone-due"
            icon="calendar"
            title="Due"
            subtitle={dueWords()}
            chevron
            onPress={() => void chooseDue()}
          />
          <Show when={others().length > 0}>
            <ListRow
              testTag="milestone-after"
              ref={(node) => {
                place = node
              }}
              icon="milestone"
              title="Comes after"
              subtitle={milestoneOf(after() ?? '')?.name ?? 'None, it is the first'}
              chevron
              onPress={() => void chooseAfter()}
            />
          </Show>
        </Column>
      </Scroll>
    </Page>
  )
}
