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
import { canClone, clone, hand, handKey, isBusy, isReach, type Problem, suggestedPath } from '../actions'
import { num, obj, str } from '../model/api'
import { useWorld } from '../store'
import { Gate } from '../ui/gate'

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
  const [able, setAble] = createSignal<boolean | null>(null)
  void canClone().then(setAble)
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

  const goOn = async () => {
    const e = env()
    if (!e || !problem) return
    iii.nav.pop(me)
    await hand(e, problem, reach)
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
          when={env() && repository() && able() !== false}
          fallback={
            <EmptyState
              testTag="no-clone"
              icon="folder-x"
              title={`${env()?.project ?? 'This project'} has no folder on this computer`}
              description={
                repository()
                  ? 'An agent works in the project’s own folder. Open that folder on the iii cloud page of this computer, then hand it over again.'
                  : 'An agent works in the project’s own folder, and this project has no repository to bring it from.'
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
            <Show when={failed()}>
              <Text tone="danger" testTag="clone-failed">
                {failed()}
              </Text>
            </Show>
            <Row gap={8} wrap>
              <Button
                testTag="bring"
                kind="primary"
                icon="download"
                loading={since() !== null}
                enabled={able() === true && !!path().trim() && iii.env.online && !here()}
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
