/** "Add to the message": something to press, files, and what the other workers of this engine have. */
import {
  Avatar,
  Button,
  batch,
  Card,
  Column,
  createEffect,
  createSignal,
  For,
  Icon,
  IconButton,
  ListRow,
  onCleanup,
  Row,
  Scroll,
  Show,
  Spinner,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { asked } from '../../ui/src/ask'
import { lastWins } from '../../ui/src/reads'
import type { Conversation, Thing, ThingItem, ThingKind } from './api'
import { act, call, say } from './api'
import { attach, attachStored, canAttach } from './attached'
import { isComputer, Loading } from './parts'
import { namesOf } from './question'
import { size, workerOf } from './rows'
import { status } from './state'
import { addedIn, addThing, change, kinds } from './things'

/** A folder that was gone into. */
type Inside = Pick<ThingItem, 'id' | 'title'>

/** Looks for one of these, and goes into what has others in it. */
function Finding(props: { of: ThingKind; onBack: () => void; onChoose: (item: ThingItem) => Promise<unknown> }) {
  const [text, setText] = createSignal('')
  const [inside, setInside] = createSignal<readonly Inside[]>([])
  const [found, setFound] = createSignal<{ items: ThingItem[]; more: boolean } | null>(null)
  const [error, setError] = createSignal<string | null>(null)
  const [taking, setTaking] = createSignal<string | null>(null)
  const at = () => inside()[inside().length - 1]
  /** Who types is let finish; a list that was opened is asked for at once. */
  let typing = false
  const look = lastWins(() =>
    call<{ items: ThingItem[]; more: boolean }>('thing::search', {
      kind: props.of.kind,
      text: text().trim(),
      ...(at() ? { inside: at().id } : {}),
    }),
  )
  createEffect(() => {
    text()
    inside()
    const soon = setTimeout(
      () =>
        void look().then(
          (all) => {
            if (!all) return
            setError(null)
            setFound(all)
          },
          (e) => setError(say(e)),
        ),
      typing ? 250 : 0,
    )
    onCleanup(() => clearTimeout(soon))
  })
  const go = (to: readonly Inside[]) => {
    typing = false
    setFound(null)
    batch(() => {
      setText('')
      setInside(to)
    })
  }
  const choose = async (item: ThingItem) => {
    if (item.opens) {
      go([...inside(), item])
      return
    }
    if (taking()) return
    setTaking(item.id)
    await props.onChoose(item)
    setTaking(null)
  }
  return (
    <Column gap={8}>
      <Row gap={4} align="center">
        <IconButton
          testTag="add-back"
          icon="chevron-left"
          label="Back"
          onPress={() => (inside().length > 0 ? go(inside().slice(0, -1)) : props.onBack())}
        />
        <Text role="strong" weight={1} maxLines={1} text={at()?.title ?? `${props.of.name} from ${props.of.worker}`} />
      </Row>
      <TextField
        testTag="add-search"
        autofocus={isComputer()}
        leadingIcon="search"
        clearable
        placeholder="Search"
        value={text()}
        onChange={(words) => {
          typing = true
          setText(words)
        }}
      />
      <Show when={!error()} fallback={<Text testTag="add-error" tone="secondary" padding={12} text={error() ?? ''} />}>
        <Show when={found()} fallback={<Loading />}>
          {(all) => (
            <Scroll height={Math.min(300, Math.max(1, all().items.length) * 56 + (all().more ? 30 : 0))}>
              <Show when={all().items.length === 0}>
                <Text testTag="add-none" tone="muted" padding={12} text="Nothing was found." />
              </Show>
              <For each={all().items}>
                {(item) => (
                  <ListRow
                    testTag={`item-${item.id}`}
                    height={56}
                    padding={[0, 8]}
                    title={item.title}
                    subtitle={item.text}
                    chevron={item.opens}
                    enabled={taking() === null || taking() === item.id}
                    trailing={
                      <Show when={taking() !== item.id} fallback={<Spinner />}>
                        <Text role="codeSmall" tone="muted" text={item.hint} />
                      </Show>
                    }
                    onPress={() => void choose(item)}
                  />
                )}
              </For>
              <Show when={all().more}>
                <Text role="small" tone="muted" padding={[6, 8]} text="There are more. Write some of its name." />
              </Show>
            </Scroll>
          )}
        </Show>
      </Show>
    </Column>
  )
}

/** All that can be added. `field`: the key of the field it goes into. */
export function Adding(props: { field: string; conversation: Conversation; onDone: () => void }) {
  const [text, setText] = createSignal('')
  const [kind, setKind] = createSignal<ThingKind | null>(null)
  const make = () => {
    change(props.field, { ask: asked(text().trim(), namesOf(props.conversation.people)), from: null })
    props.onDone()
  }
  const files = () => {
    // The press is what lets the app ask for files: it goes first.
    void attach(props.field, props.conversation.id)
    props.onDone()
  }
  const take = (item: ThingItem) => {
    const { kind: of } = kind() as ThingKind
    if (of === 'file') {
      attachStored(props.field, props.conversation.id, item)
      props.onDone()
      return Promise.resolve()
    }
    return act(async () => {
      const thing = await call<Thing>('thing::get', { kind: of, id: item.id })
      if (addThing(props.field, thing)) props.onDone()
    })
  }
  const some = (ready: boolean) => (kinds().some((k) => k.ready) ? kinds().filter((k) => k.ready === ready) : [])
  const pairs = () => some(true).flatMap((k, i, all) => (i % 2 ? [] : [[k, all[i + 1]]]))
  const Kind = (p: { of: ThingKind | undefined }) => (
    <Column weight={1}>
      <Show when={p.of} keyed>
        {(k: ThingKind) => (
          <ListRow
            testTag={`kind-${k.kind}`}
            padding={[0, 8]}
            title={k.name}
            subtitle={k.worker}
            leading={
              <Avatar name="" shape="rounded" icon={workerOf(k.kind).icon} hue={workerOf(k.kind).hue} size={28} />
            }
            onPress={() => setKind(k)}
          />
        )}
      </Show>
    </Column>
  )
  return (
    <Show when={!kind()} fallback={<Finding of={kind() as ThingKind} onBack={() => setKind(null)} onChoose={take} />}>
      <Column gap={4}>
        {/* A message has one: a second would take the place of the first. */}
        <Show when={!addedIn(props.field).ask}>
          <Card selected padding={[7, 7, 7, 12]}>
            <Row gap={10} align="center">
              <Icon name="wand-sparkles" size={14} />
              <TextField
                testTag="make-text"
                weight={1}
                role="body"
                placeholder="Thursday, Friday or Monday?"
                imeAction="done"
                value={text()}
                onChange={setText}
                onSubmit={make}
              />
              <Button testTag="make" small kind="primary" onPress={make}>
                Make it
              </Button>
            </Row>
          </Card>
        </Show>
        <Show when={canAttach()}>
          <ListRow
            testTag="add-files"
            icon="paperclip"
            padding={[0, 8]}
            title={isComputer() ? 'Files from this computer' : 'Photos, camera and files'}
            onPress={files}
          />
        </Show>
        <Show when={some(true).length > 0}>
          <Text role="micro" tone="muted" padding={[8, 8, 0, 8]} text="From your workers" />
          <For each={pairs()}>
            {([one, two]) => (
              <Row gap={2} align="start">
                <Kind of={one} />
                <Kind of={two} />
              </Row>
            )}
          </For>
          <For each={some(false)}>
            {(k) => (
              <Row testTag={`not-${k.kind}`} gap={12} padding={[6, 8]} align="center">
                <Avatar name="" shape="rounded" icon={workerOf(k.kind).icon} size={28} />
                <Column weight={1}>
                  <Text tone="muted" text={`${k.name}, ${k.worker}`} />
                  <Text role="small" tone="faint" text={k.why} />
                </Column>
              </Row>
            )}
          </For>
        </Show>
        <Show when={canAttach()}>
          <Text
            role="small"
            tone="muted"
            padding={[6, 8, 4, 8]}
            text={`Up to ${size(status()?.max_file_bytes ?? 0).replace('.0 ', ' ')} each`}
          />
        </Show>
      </Column>
    </Show>
  )
}
