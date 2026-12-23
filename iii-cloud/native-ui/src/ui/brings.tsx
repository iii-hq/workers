/** What a version that waits brings once it goes on, over what is said of any version; and a value it lacks, from where it is. */

import { Column, createMemo, For, iii, Row, Show, Steps } from '@iii-dev/native-ui'
import { given, isBusy, nowHas } from '../actions'
import { give, SAVE, setKey } from '../actions-inside'
import type { Deployment, Env } from '../model/api'
import { sum } from '../model/day'
import { missingOf } from '../model/needs'
import { bringsOf, hostOf, type Plan, readPlan } from '../model/settings'
import type { Values } from '../model/values'
import { and, MINUTE, shareText } from '../model/words'
import { cloud, envPath, useRead, valuesAsk, type World } from '../store'
import { HoldOr } from './give'
import { Heading, Small } from './parts'

export function Brings(props: { env: Env; d: Deployment; world: World }) {
  const env = () => props.env
  const plan = useRead<Plan | null>(() =>
    props.d.sha && !props.d.uploaded
      ? {
          key: `plan ${env().id} ${props.d.sha}`,
          every: 5 * MINUTE,
          run: async () => readPlan(await cloud(`${envPath(env())}/plan`, { commit: props.d.sha })),
        }
      : null,
  )
  const values = useRead<Values>(() => (missingOf(props.d).length ? valuesAsk(env()) : null))
  const lacks = createMemo(() => missingOf(props.d).filter((name) => !given(props.d).has(name)))
  const found = (name: string) => values().value?.values.find((v) => v.name === name)
  const envs = () => props.world.projects().find((p) => p.id === env().projectId)?.envs ?? []
  const from = (name: string) => envs().find((e) => found(name)?.copies.includes(e.id))
  /** Where the same commit serves already. */
  const tried = createMemo(() =>
    envs().find((e) => e.id !== env().id && e.current?.sha && e.current.sha === props.d.sha),
  )
  const steps = () => {
    const t = tried()
    const asked = sum(t?.bars?.requests ?? null)
    return [
      ...(t
        ? [
            {
              title: `${t.name} has it already`,
              detail: asked ? `${shareText(sum(t.bars?.errors ?? null), asked)} there in the last 24 h.` : undefined,
              state: 'done' as const,
            },
          ]
        : []),
      ...bringsOf(plan().value ?? null, env().current?.number ?? null, hostOf(env().url)),
    ]
  }
  const copyIt = async (name: string, e: Env) => {
    if (await give(env(), name, { set: false, at: null }, { how: 'copy', from: e })) nowHas(props.d, name)
  }
  return (
    <Column gap={18}>
      <For each={lacks()}>
        {(name) => (
          <Show when={props.world.can(SAVE) && values().value?.save === 'ok' && from(name)}>
            {(e) => (
              <Column gap={8} testTag={`has-it:${name}`}>
                <Small>
                  {`${found(name)?.readers.length ? `${and(found(name)?.readers ?? [])} will read ${name}. ` : ''}${e().name} has one: it can be copied without being shown, where both may share it.`}
                </Small>
                <Row>
                  <HoldOr
                    testTag={`copy:${name}`}
                    env={env()}
                    enabled={iii.env.online}
                    loading={isBusy(setKey(env(), name))}
                    onDone={() => void copyIt(name, e())}
                    text={`Copy ${e().name}’s`}
                  />
                </Row>
              </Column>
            )}
          </Show>
        )}
      </For>
      <Column gap={10} testTag="brings">
        <Heading title="WHEN IT GOES ON" />
        <Steps testTag="brings-steps" items={steps()} />
        <Small testTag="brings-unread" visible={!!plan().error && !plan().value}>
          What else it does couldn’t be read.
        </Small>
      </Column>
    </Column>
  )
}
