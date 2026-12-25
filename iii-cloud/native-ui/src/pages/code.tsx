/** A hand-off needs the project's code on this computer: here it is brought, then the hand-off goes on. */

import {
  Button,
  Column,
  createMemo,
  createSignal,
  EmptyState,
  iii,
  type JsonObject,
  onCleanup,
  Page,
  Row,
  Show,
  Spinner,
  Text,
  Timestamp,
  usePage,
} from '@iii-dev/native-ui'
import {
  type Brought,
  clone,
  hand,
  handKey,
  isBusy,
  type NotPassed,
  type Passed,
  type Problem,
  suggestedPath,
} from '../actions'
import { type Came, named } from '../change'
import { isReach } from '../model/agents'
import { num, obj, str } from '../model/api'
import { FN, toast, useWorld } from '../store'
import { Field } from '../ui/field'
import { Gate } from '../ui/gate'
import { CameOf, fromAway, openAgent, Refused } from '../ui/hand'

const readProblem = (raw: unknown): Problem | null => {
  const o = obj(raw)
  const [from, to] = [num(o?.from), num(o?.to)]
  if (from === null || to === null) return null
  return {
    from,
    to,
    says: str(o?.says) ?? 'Something happened here',
    deployment: str(o?.deployment),
    worker: str(o?.worker),
    failed: o?.failed === true,
  }
}

export function CodePage(props: { params: JsonObject }) {
  const me = usePage()
  const id = String(props.params.env ?? '')
  const reach = isReach(props.params.reach) ? props.params.reach : 'look'
  const problem = readProblem(props.params.problem)
  const world = useWorld(() => [id])
  const env = createMemo(() => world.env(id))
  const project = createMemo(() => world.projects().find((p) => p.id === env()?.projectId))
  const repository = () => project()?.repository ?? null
  const able = () => world.can(FN.clone)
  const [typed, setTyped] = createSignal<string | null>(null)
  const path = () =>
    typed() ??
    suggestedPath(
      (world.look().value?.folders ?? []).map((f) => f.path),
      repository() ?? '',
    )
  const [since, setSince] = createSignal<number | null>(null)
  const [failed, setFailed] = createSignal('')
  const [here, setHere] = createSignal<{ path: string; there: boolean } | null>(null)
  const [came, setCame] = createSignal<Passed | null>(null)
  const [refused, setRefused] = createSignal<NotPassed | null>(null)

  let gone = false
  onCleanup(() => {
    gone = true
  })
  const goOn = async () => {
    const e = env()
    if (!e || !problem) return
    setFailed('')
    const said = await hand(e, problem, reach)
    if (said === null) return
    if (gone) return void toast(...fromAway(said, e))
    // It was there a moment ago: moved, or let go of, while the agent was called.
    if (said === 'no folder')
      return void setFailed('The code came, and its folder isn’t known any more. No agent was started.')
    if ('failed' in said) return void setRefused(said)
    if (said.note || said.draft) return void setCame(said)
    iii.nav.pop(me)
    openAgent(said.id)
  }
  const bring = async () => {
    const [of, repo] = [project(), repository()]
    const to = path().trim()
    if (!of || !repo || !to || since() !== null) return
    setFailed('')
    setSince(Date.now())
    const came = await clone(of, repo, to)
    setSince(null)
    await tell(came)
  }
  /** The agent starts for who waits for it here: for who left, nothing is started. */
  const tell = async (x: Came<Brought> | null, known = false): Promise<void> => {
    if (!x) return
    if (gone) {
      const then = x.is === 'done' ? '. No agent was started' : ''
      // What became known later was said already.
      if (!known || then)
        toast(named(repository() ?? undefined, `${x.says}${then}`), x.is === 'done' ? 'info' : 'error')
      return
    }
    if (x.is === 'done') {
      setHere(x.gave)
      return goOn()
    }
    setFailed(x.says)
    if (x.is === 'not_known') void x.later.then((y) => tell(y, true))
  }
  return (
    <Page testTag="code" title="Bring the code here">
      <Gate world={world}>
        <Show
          when={env() && repository() && able()}
          fallback={
            <EmptyState
              testTag="no-clone"
              icon="folder-x"
              title={`${env()?.project ?? 'This project'} has no folder on this computer`}
              description={
                repository()
                  ? 'An agent works in the project’s own folder, and the iii-cloud worker on this computer is too old to bring it here.'
                  : 'An agent works in the project’s own folder, and this project has no repository to bring it from: its code is sent by your CI. A question needs no folder.'
              }
            />
          }
        >
          <Column gap={16} padding={20}>
            <Text tone="secondary">
              {`An agent works in the project’s own folder, and ${env()?.project} has none on this computer yet. ${repository()} is copied from GitHub, then the agent starts.`}
            </Text>
            <Field
              testTag="path"
              label="Folder"
              value={path()}
              onChange={setTyped}
              keyboard="url"
              enabled={since() === null && !here()}
            />
            <Show when={since()}>
              {(at) => (
                <Row gap={10} align="center" testTag="bringing">
                  <Spinner />
                  <Text weight={1}>Copying from GitHub</Text>
                  <Timestamp at={at()} style="elapsed" role="code" tone="muted" />
                </Row>
              )}
            </Show>
            <Show when={here()}>
              {(at) => (
                <Text testTag="is-here" maxLines={3}>
                  {at().there ? `It was already in ${at().path}. Nothing in it changed.` : `It is in ${at().path}.`}
                </Text>
              )}
            </Show>
            <Show when={failed()}>
              <Text tone="danger" testTag="clone-failed">
                {failed()}
              </Text>
            </Show>
            <Show when={came()}>{(c) => <CameOf of={c()} onDone={() => iii.nav.pop(me)} />}</Show>
            <Show when={refused() && env()}>
              {(e) => <Refused of={refused() as NotPassed} env={e()} world={world} onSee={() => iii.nav.pop(me)} />}
            </Show>
            <Row gap={8} wrap visible={!came()}>
              {/* It came, and the agent didn't start: only that is tried again. */}
              <Button
                testTag={here() ? 'start' : 'bring'}
                kind="primary"
                icon={here() ? undefined : 'download'}
                loading={since() !== null || (!!here() && isBusy(handKey({ id })))}
                enabled={!!path().trim() && iii.env.online}
                onPress={() => void (here() ? goOn() : bring())}
              >
                {here() ? 'Start the agent' : 'Bring it here'}
              </Button>
              <Button
                testTag="without"
                kind="ghost"
                enabled={since() === null}
                loading={!!env() && isBusy(handKey({ id }))}
                onPress={() => iii.nav.pop(me)}
              >
                Not now
              </Button>
            </Row>
          </Column>
        </Show>
      </Gate>
    </Page>
  )
}
