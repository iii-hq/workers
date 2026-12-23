/**
 * How an environment is set, in two sentences: each word that can be another
 * is changed under them, and counts from the next deploy on. Its addresses,
 * and the same settings as code, beside or behind.
 */

import {
  type Accessor,
  Button,
  Chip,
  CodeView,
  Column,
  createMemo,
  createSignal,
  Divider,
  EmptyState,
  For,
  type Hue,
  Icon,
  IconButton,
  iii,
  type JSX,
  type JsonObject,
  ListDetail,
  onCleanup,
  Page,
  Row,
  Scroll,
  Segmented,
  Sentence,
  Show,
  Spinner,
  Steps,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { copy, isBusy, start, startKey } from '../actions'
import {
  addDomain,
  checkDomain,
  deployAgain,
  domainKey,
  lastChange,
  mayChange,
  saveSetting,
  settingsKey,
  stop,
  takeDomain,
} from '../actions-inside'
import { type Env, obj, str } from '../model/api'
import {
  awayDomain,
  DOMAIN,
  type Domain,
  inFile,
  lettersOf,
  readDomains,
  readSettings,
  recordsOf,
  type Settings,
  sentencesOf,
  TRIGGER,
  typedHost,
  WHO,
  type Word,
  waitingText,
  wasText,
  worthOf,
  written,
  wrongWith,
} from '../model/settings'
import { shortName } from '../model/text'
import { inTheWay } from '../model/versions'
import { MINUTE, Refusal, why } from '../model/words'
import { type Ask, again, cloud, deploymentsAsk, envPath, FN, groupsAsk, useRead, useWorld, type World } from '../store'
import { EnvFrame } from '../ui/envframe'
import { Away, AwayButton, HoldOr } from '../ui/give'
import { Heading, How, low, room, Small } from '../ui/parts'
import { useSoon } from '../ui/soon'

const PANEL = 340
const read = <T,>(key: string, every: number, path: string, as: (raw: unknown) => T | null): Ask<T> => ({
  key,
  every,
  run: async () => {
    const value = as(await cloud(path))
    if (value === null) throw new Refusal('UNREADABLE', 'iii cloud answered something this version can’t read')
    return value
  },
})
const settingsAsk = (e: Env) => read(`settings ${e.id}`, MINUTE, envPath(e), readSettings)
const domainsAsk = (e: Env) => read(`domains ${e.id}`, MINUTE, `${envPath(e)}/domains`, readDomains)
const blockAsk = (e: Env) =>
  read(`block ${e.id}`, 5 * MINUTE, `${envPath(e)}/cloud-block`, (raw) => str(obj(raw)?.yaml))

interface Of {
  env: Accessor<Env>
  hue: Accessor<Hue>
  world: World
}
const mayTouch = (p: Of): boolean => p.world.can(FN.write) && mayChange(p.world, p.env())
const Framed = (props: { params: JsonObject; name: string; tab?: 'settings'; children: (of: Of) => JSX.Element }) => {
  const [id, setId] = createSignal(String(props.params.id ?? ''))
  const world = useWorld(() => [id()])
  return (
    <EnvFrame
      testTag={props.name}
      world={world}
      id={id()}
      tab={props.tab}
      alone
      tree={props.tab ? undefined : false}
      onSelect={setId}
    >
      {(env, hue) => (
        <Show when={env().id} keyed>
          {(_id: string) => props.children({ env, hue, world })}
        </Show>
      )}
    </EnvFrame>
  )
}

// ── The sentences ───────────────────────────────────────────────────────────

const LABEL: Record<Word, string> = {
  trigger: 'What deploys it',
  branch: 'The branch it follows',
  manifest: 'Its compose file',
  build: 'The command that builds it',
  release: 'What runs before a version is live',
  worker: 'Who runs it',
  path: 'The address asked before a version is live',
  timeout: 'How long it may take to answer',
  access: 'Who can open it',
  power: 'Whether it runs',
  name: 'Its name',
}
const HINT: Partial<Record<Word, string>> = {
  build: 'Leave it empty and each worker is built as it says itself.',
  release:
    'Once, before a new version’s workers start. If it fails, the version doesn’t go live. Leave it empty for nothing.',
  path: 'It must answer that all is well, or the version doesn’t go live. Leave it empty to ask nothing.',
  timeout: 'One that takes longer doesn’t go live.',
  access: 'What is for programs, under /api, stays open to anyone either way.',
}

/** What a word can be instead, and what that does. */
function Editor(props: {
  of: Of
  s: Settings
  word: Word
  workers: readonly string[]
  /** What was typed: the page's, so that it is still there when the page is turned or folded. */
  typed: Accessor<string>
  onType: (text: string) => void
  /** Its name and the way out are in the bar over it. */
  barred?: boolean
  onClose: () => void
}) {
  const env = () => props.of.env()
  const typed = () => props.typed()
  const setTyped = (text: string) => props.onType(text)
  const to = () => written(props.word, typed())
  const wrong = () => wrongWith(props.word, to())
  const busy = () => isBusy(settingsKey(env())) || isBusy(startKey(env()))
  const save = async () => {
    if (!wrong() && (await saveSetting(env(), props.s, props.word, to(), props.workers))) props.onClose()
  }
  const Pick = (of: { all: readonly (readonly [id: string, text: string])[] }) => (
    <Segmented
      testTag="pick"
      options={of.all.map(([, text]) => text)}
      selected={of.all.findIndex(([id]) => id === typed())}
      onSelect={(i) => setTyped(of.all[i]?.[0] ?? '')}
    />
  )
  const stopped = () => props.s.status !== 'active'
  return (
    <Column gap={10} testTag={`editor:${props.word}`}>
      <Show when={!props.barred}>
        <Row gap={8} align="center">
          <Text role="strong" weight={1} maxLines={2}>
            {LABEL[props.word]}
          </Text>
          <IconButton testTag="close-editor" icon="x" label="Close" onPress={() => props.onClose()} />
        </Row>
      </Show>
      <Show
        when={props.word !== 'power'}
        fallback={
          <>
            <Small testTag="power-does">
              {!stopped()
                ? 'Stopped, nobody can open it until somebody starts it again. What it keeps stays.'
                : env().ownerOnly
                  ? 'Ask an owner of the team.'
                  : 'It starts with the version it had.'}
            </Small>
            <Show when={!stopped() || !env().ownerOnly}>
              <Row>
                <HoldOr
                  testTag="power"
                  env={env()}
                  text={stopped() ? 'Start it' : env().production ? 'Hold to stop it' : 'Stop it'}
                  enabled={iii.env.online && !env().starting}
                  loading={busy()}
                  onDone={() => void (stopped() ? start(env()) : stop(env()))}
                />
              </Row>
            </Show>
          </>
        }
      >
        <Show when={props.word === 'trigger'}>
          <Pick
            all={[
              ...(props.s.branch ? [['push', TRIGGER.push] as const] : []),
              ['ci', 'Your CI asks'],
              ['prebuilt', 'Your CI builds'],
            ]}
          />
        </Show>
        <Show when={props.word === 'access'}>
          <Pick
            all={[
              ['public', WHO.public],
              ['team', WHO.team],
            ]}
          />
        </Show>
        <Show when={props.word === 'worker'}>
          <Row gap={6} wrap>
            <For each={props.workers}>
              {(w) => (
                <Chip
                  testTag={`runs:${w}`}
                  text={shortName(w, 28)}
                  selected={typed() === w}
                  onPress={() => setTyped(w)}
                />
              )}
            </For>
          </Row>
        </Show>
        <Show when={!['trigger', 'access', 'worker'].includes(props.word)}>
          <TextField
            testTag="word"
            a11yLabel={LABEL[props.word]}
            autocorrect={false}
            mono
            imeAction="done"
            value={typed()}
            enabled={!busy()}
            onChange={setTyped}
            onSubmit={() => void save()}
          />
        </Show>
        <Small testTag="hint" tone={wrong() && typed() ? 'warning' : 'muted'} visible={!!(wrong() ?? HINT[props.word])}>
          {(typed() ? wrong() : null) ?? HINT[props.word] ?? wrong() ?? ''}
        </Small>
        <Small testTag="in-file" visible={inFile(props.s, props.word)}>
          {`${props.s.manifest ?? 'The compose file'} sets it too. Changed here, the next deploy waits until somebody chooses between them.`}
        </Small>
        <Row gap={8} align="center">
          <Button
            testTag="save"
            kind="primary"
            enabled={iii.env.online && !wrong() && to() !== worthOf(props.s, props.word)}
            loading={busy()}
            onPress={() => void save()}
          >
            Save it
          </Button>
          <Small weight={1} maxLines={2}>
            {props.word === 'name' ? '' : 'What serves now stays as it is.'}
          </Small>
        </Row>
      </Show>
    </Column>
  )
}
function Whole(props: { of: Of; s: Accessor<Settings>; beside: boolean }) {
  const p = () => props.of
  const env = () => p().env()
  const [word, setWord] = createSignal<Word | null>(null)
  const [typed, setTyped] = createSignal('')
  onCleanup(() => setTyped(''))
  const pick = (w: Word | null) => {
    setTyped((w && worthOf(props.s(), w)) ?? '')
    setWord(w)
  }
  const deployments = useRead(() => deploymentsAsk(env()))
  const groups = useRead(() => groupsAsk(env()))
  const workers = createMemo(() => [...new Set((groups().value ?? []).flatMap((g) => g.workers))])
  const block = useRead<string>(() => (props.beside ? blockAsk(env()) : null))
  const phone = () => room() === 'phone'
  const may = () => mayTouch(p())
  const going = () => inTheWay(deployments().value ?? [])
  const serves = () => {
    const d = env().current
    return d?.sha && !d.uploaded && props.s().trigger !== 'prebuilt' && props.s().status === 'active' ? d : null
  }
  const Go = (at: { page: string; icon: string; text: string }) => (
    <Row>
      <Button
        testTag={`to:${at.page}`}
        kind="ghost"
        icon={at.icon}
        trailingIcon="chevron-right"
        onPress={() => void iii.nav.push(at.page, { id: env().id })}
      >
        {at.text}
      </Button>
    </Row>
  )
  const Opened = (at: { barred?: boolean }) => (
    <Show when={word()} keyed>
      {(w: Word) => (
        <Editor
          of={p()}
          s={props.s()}
          word={w}
          workers={workers()}
          typed={typed}
          onType={setTyped}
          barred={at.barred}
          onClose={() => pick(null)}
        />
      )}
    </Show>
  )
  const Main = () => (
    <Column weight={1}>
      <Scroll weight={1} gap={18} padding={phone() ? [10, 16, 24, 16] : [14, 20, 24, 20]} testTag="sentences">
        <How env={env()} hue={p().hue()} world={p().world} />
        <For each={[0, 1]}>
          {(i) => (
            <Column gap={14}>
              <Sentence
                testTag={`sentence:${i}`}
                role="title"
                parts={sentencesOf(props.s())[i]}
                active={word()}
                onSelect={(slot) => may() && pick(word() === slot ? null : (slot as Word))}
              />
              <Show when={!phone() && word() && (['access', 'power', 'name'].includes(word() ?? '') ? 1 : 0) === i}>
                <Opened />
              </Show>
            </Column>
          )}
        </For>
        <Small testTag="who-may">
          {!p().world.can(FN.write)
            ? 'It can’t be changed from here: the iii-cloud worker on this computer is too old for it.'
            : env().production
              ? `Only owners and admins of the team deploy it and change this.${may() ? '' : ' Ask one of them.'}`
              : may()
                ? 'Press an underlined word to change it.'
                : 'You can look at it. Ask an owner of the team to change it.'}
        </Small>
        <Show when={!props.beside}>
          <Column>
            <Go page="domains" icon="globe" text="Its addresses" />
            <Go page="config" icon="sliders-horizontal" text="What each worker is told" />
          </Column>
        </Show>
        <Show when={props.beside && block().value}>
          {(yaml) => (
            <Column gap={8} testTag="as-code">
              <Row gap={8} align="center">
                <Column weight={1}>
                  <Heading title="THE SAME, AS CODE" />
                </Column>
                <Button
                  testTag="copy-block"
                  kind="outline"
                  icon="copy"
                  small
                  onPress={() => void copy(yaml(), 'Copied. Paste it into the compose file.')}
                >
                  Copy it
                </Button>
              </Row>
              <CodeView language="yaml" text={yaml()} />
            </Column>
          )}
        </Show>
        <Small testTag="remove">To remove it, go to iii cloud, among its settings.</Small>
        <Show when={low()}>
          <Waiting />
        </Show>
      </Scroll>
      <Show when={!low()}>
        <Waiting />
      </Show>
    </Column>
  )
  /** What was changed and doesn't count yet, and what makes it count. */
  const Waiting = () => (
    <Show when={props.s().pending.length}>
      <Divider />
      <Column gap={8} padding={low() ? 0 : [10, 16]} testTag="foot">
        <Text role="smallStrong" maxLines={3} testTag="waiting">
          {waitingText(props.s())}
        </Text>
        <Small testTag="waiting-does">
          {going()
            ? `They count from the deploy after #${going()?.number} on.`
            : serves()
              ? `From the next deploy on, not before. Deployed now, it is #${serves()?.number}’s commit again, and what serves answers until that is live.`
              : 'From the next deploy on, not before.'}
        </Small>
        <Show when={may() ? lastChange(env()) : null}>
          {(c) => (
            <Row gap={8} align="center" testTag="was">
              <Small weight={1} maxLines={2}>
                {wasText(c().before, c().word)}
              </Small>
              <Button
                testTag="put-back"
                kind="ghost"
                small
                enabled={iii.env.online && !isBusy(settingsKey(env()))}
                onPress={() =>
                  void saveSetting(env(), props.s(), c().word, worthOf(c().before, c().word), workers(), c().before)
                }
              >
                Put it back
              </Button>
            </Row>
          )}
        </Show>
        <Show when={may() && !going() && deployments().value && serves()}>
          {(d) => (
            <Row>
              <HoldOr
                testTag="deploy"
                env={env()}
                primary
                text="Deploy now"
                enabled={iii.env.online}
                loading={isBusy(settingsKey(env()))}
                onDone={() => void deployAgain(env(), d())}
              />
            </Row>
          )}
        </Show>
      </Column>
    </Show>
  )
  return (
    // On a phone a word has a page of its own, with its own way back. A desktop loses the height of a list right in a row.
    <Column weight={1}>
      <ListDetail
        weight={1}
        listTitle="Settings"
        testTag="settings-panes"
        listFill
        showDetail={phone() && word() !== null}
        onDismiss={() => pick(null)}
        list={<Main />}
        detail={
          <Show when={phone() && word()}>
            {(w) => (
              <Page testTag="word-page" title={LABEL[w()]} subtitle={`${env().project} ${env().name}`}>
                <Scroll weight={1} padding={[12, 16, 24, 16]}>
                  <Opened barred />
                </Scroll>
              </Page>
            )}
          </Show>
        }
      />
    </Column>
  )
}

export function SettingsPage(props: { params: JsonObject }) {
  return (
    <Framed params={props.params} name="settings" tab="settings">
      {(of) => {
        const settings = useRead(() => settingsAsk(of.env()))
        return (
          <Show
            when={settings().value}
            fallback={
              <Column weight={1}>
                <Show
                  when={settings().error}
                  fallback={
                    <Column padding={32} align="center">
                      <Spinner />
                    </Column>
                  }
                >
                  {(e) => (
                    <EmptyState
                      testTag="settings-failed"
                      icon="settings"
                      title="Couldn’t read how it is set"
                      description={`${why(e())}.`}
                    />
                  )}
                </Show>
              </Column>
            }
          >
            {(s) => (
              // The sentences are the same ones in every size: turned or folded, what was begun is still open.
              <Row weight={1} align="stretch">
                <Whole of={of} s={s} beside={room() !== 'phone'} />
                <Show when={room() !== 'phone'}>
                  <Divider vertical />
                  <Column width={PANEL} testTag="beside">
                    <Scroll weight={1} padding={16} gap={16}>
                      <Domains of={of} />
                      <Button
                        testTag="to:config"
                        kind="ghost"
                        icon="sliders-horizontal"
                        trailingIcon="chevron-right"
                        onPress={() => void iii.nav.push('config', { id: of.env().id })}
                      >
                        What each worker is told
                      </Button>
                    </Scroll>
                  </Column>
                </Show>
              </Row>
            )}
          </Show>
        )
      }}
    </Framed>
  )
}

// ── Its addresses ───────────────────────────────────────────────────────────

function One(props: { of: Of; d: Domain; own: string | null }) {
  const env = () => props.of.env()
  const open = () => props.d.status === 'active'
  const [leaving, setLeaving] = createSignal(false)
  const busy = () => isBusy(domainKey(env(), props.d.host))
  const step = (): number => ({ pending_dns: 0, verifying: 1, failed: 1, active: 3 })[props.d.status]
  return (
    <Column gap={10} testTag={`domain:${props.d.host}`}>
      <Row gap={10} align="center">
        <Text role="heading" weight={1} maxLines={3} tone={open() ? 'default' : 'muted'}>
          {props.d.host}
        </Text>
        <Icon
          name={open() ? 'circle-check' : props.d.status === 'failed' ? 'circle-x' : 'circle-dashed'}
          tone={open() ? 'success' : props.d.status === 'failed' ? 'danger' : 'warning'}
        />
      </Row>
      <Show when={!open()}>
        <Column gap={2}>
          <Text role="strong" testTag="domain-title">
            {DOMAIN[props.d.status][0]}
          </Text>
          <Small>{DOMAIN[props.d.status][1]}</Small>
        </Column>
        <Steps
          axis="horizontal"
          compact
          items={['Records', 'Certificate', 'Open'].map((title, i) => ({
            title,
            state: i < step() ? 'done' : i > step() ? 'pending' : props.d.status === 'failed' ? 'failed' : 'active',
          }))}
        />
        <Show when={props.d.status === 'pending_dns'}>
          <For each={recordsOf(props.d, props.own)}>
            {(r) => (
              <Column testTag={`record:${r.type}`}>
                <Small>{`${r.type} record`}</Small>
                <For
                  each={[
                    ['name', r.name],
                    ['value', r.value],
                  ]}
                >
                  {([what, text]) => (
                    <Row gap={8} align="center">
                      <Small width={40}>{what}</Small>
                      <Text role="code" weight={1} maxLines={4} selectable>
                        {text}
                      </Text>
                      <IconButton
                        testTag={`copy:${r.type}:${what}`}
                        icon="copy"
                        label={`Copy the ${r.type} record’s ${what}`}
                        onPress={() => void copy(text, `Copied the ${what}`)}
                      />
                    </Row>
                  )}
                </For>
              </Column>
            )}
          </For>
        </Show>
      </Show>
      <Row gap={8} wrap>
        <Show when={!open() && mayTouch(props.of)}>
          <Button
            testTag={`check:${props.d.host}`}
            kind="primary"
            small
            enabled={iii.env.online}
            loading={busy()}
            onPress={() => void checkDomain(env(), props.d)}
          >
            Check now
          </Button>
        </Show>
        <Show when={props.d.status === 'pending_dns'}>
          <Button
            testTag={`send:${props.d.host}`}
            kind="outline"
            icon="share-2"
            small
            onPress={() =>
              void Promise.resolve(iii.share({ text: lettersOf(props.d, props.own) })).catch(() => undefined)
            }
          >
            Send it to someone
          </Button>
        </Show>
        <Show when={!leaving() && mayTouch(props.of)}>
          <AwayButton name={props.d.host} small enabled={!busy() && iii.env.online} onPress={() => setLeaving(true)} />
        </Show>
      </Row>
      <Show when={leaving() && mayTouch(props.of)}>
        <Away
          env={env()}
          says={awayDomain(props.d, props.own)}
          loading={busy()}
          onAway={() => void takeDomain(env(), props.d)}
          onKeep={() => setLeaving(false)}
        />
      </Show>
    </Column>
  )
}

function Domains(props: { of: Of }) {
  const env = () => props.of.env()
  const domains = useRead(() => domainsAsk(env()))
  const settings = useRead(() => settingsAsk(env()))
  const own = () => settings().value?.host ?? null
  const all = () => domains().value ?? []
  const [adding, setAdding] = createSignal(false)
  const [typed, setTyped] = createSignal('')
  const host = () => typedHost(typed())
  useSoon(
    () => all().some((d) => d.status === 'verifying'),
    () => again((k) => k === `domains ${env().id}`),
  )
  const add = async () => {
    const h = host()
    if (h && (await addDomain(env(), h))) {
      setTyped('')
      setAdding(false)
    }
  }
  return (
    <Column gap={18} testTag="addresses">
      <Heading title="ITS ADDRESSES" />
      <Show when={own()}>
        {(h) => (
          <Row gap={8} align="center" testTag="own">
            <Column weight={1}>
              <Text role="strong" maxLines={2}>
                {h()}
              </Text>
              <Small>It comes with the environment, and always works.</Small>
            </Column>
            <IconButton
              testTag="copy-own"
              icon="copy"
              label="Copy its own address"
              onPress={() => void copy(h(), 'Copied its own address')}
            />
          </Row>
        )}
      </Show>
      <Show when={domains().error && !domains().value}>
        <Small testTag="domains-failed">{`Couldn’t read the others: ${why(domains().error)}.`}</Small>
      </Show>
      <For each={all().map((d) => d.id)}>
        {(id) => <Show when={all().find((d) => d.id === id)}>{(d) => <One of={props.of} d={d()} own={own()} />}</Show>}
      </For>
      <Small testTag="no-domains" visible={!!domains().value && !all().length}>
        It has no other. One you own, as shop.example, can bring people here too.
      </Small>
      <Show when={mayTouch(props.of) && domains().value}>
        <Show
          when={adding()}
          fallback={
            <Row>
              <Button testTag="add" kind="outline" icon="plus" onPress={() => setAdding(true)}>
                Add an address
              </Button>
            </Row>
          }
        >
          <Column gap={8} testTag="adding">
            <TextField
              testTag="host"
              a11yLabel="The address to add"
              placeholder="shop.example"
              keyboard="url"
              autocorrect={false}
              imeAction="done"
              value={typed()}
              onChange={setTyped}
              onSubmit={() => void add()}
            />
            <Small>You then get the records to write where its DNS is kept.</Small>
            <Row gap={8}>
              <Button
                testTag="add-it"
                kind="primary"
                enabled={!!host() && iii.env.online}
                loading={isBusy(domainKey(env(), ''))}
                onPress={() => void add()}
              >
                Add it
              </Button>
              <Button testTag="add-not" kind="ghost" onPress={() => setAdding(false)}>
                Not now
              </Button>
            </Row>
          </Column>
        </Show>
      </Show>
    </Column>
  )
}

export function DomainsPage(props: { params: JsonObject }) {
  return (
    <Framed params={props.params} name="domains">
      {(of) => (
        <Scroll weight={1} gap={16} padding={[10, 16, 24, 16]}>
          <How env={of.env()} hue={of.hue()} world={of.world} />
          <Domains of={of} />
        </Scroll>
      )}
    </Framed>
  )
}
