/** A hand-off needs the project's code on this computer: here it is brought, then the hand-off goes on. */

import {
  Button,
  Column,
  createMemo,
  createSignal,
  EmptyState,
  iii,
  type JsonObject,
  Page,
  Row,
  Show,
  Spinner,
  Text,
  TextField,
  Timestamp,
  usePage,
} from '@iii-dev/native-ui'
import { clone, hand, handKey, isBusy, type NotPassed, type Passed, type Problem, suggestedPath } from '../actions'
import { isReach } from '../model/agents'
import { num, obj, str } from '../model/api'
import { FN, useWorld } from '../store'
import { Gate } from '../ui/gate'
import { CameOf, openAgent, Refused } from '../ui/hand'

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
  const [here, setHere] = createSignal<string | null>(null)
  const [came, setCame] = createSignal<Passed | null>(null)
  const [refused, setRefused] = createSignal<NotPassed | null>(null)

  const goOn = async () => {
    const e = env()
    if (!e || !problem) return
    const said = await hand(e, problem, reach)
    if (said === null) return
    // The worker takes a folder from what it knows, and it doesn't know this one yet.
    if (said === 'no folder')
      return void setFailed(
        'The code is here now, but the iii-cloud worker can’t hand it to an agent from there yet. Nothing was started.',
      )
    if ('failed' in said) return void setRefused(said)
    if (said.note || said.draft) return void setCame(said)
    iii.nav.pop(me)
    openAgent(said.id)
  }
  const bring = async () => {
    const repo = repository()
    const to = path().trim()
    if (!repo || !to || since() !== null) return
    setFailed('')
    setSince(Date.now())
    const answer = await clone(repo, to)
    setSince(null)
    if ('failed' in answer) return void setFailed(answer.failed)
    setHere(answer.path)
    await goOn()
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
            <TextField
              testTag="path"
              label="Folder"
              value={path()}
              onChange={setTyped}
              keyboard="url"
              enabled={since() === null}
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
                  {`It is in ${at()}.`}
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
              <Button
                testTag="bring"
                kind="primary"
                icon="download"
                loading={since() !== null}
                enabled={!!path().trim() && iii.env.online && !here()}
                onPress={() => void bring()}
              >
                Bring it here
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
