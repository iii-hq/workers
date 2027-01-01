/**
 * The bucket editor: a new one, an existing one (`name`), or a copy of one (`from`). It never has a key in its hands:
 * the worker answers them redacted, and typing one waits for the catalogue's private field (its place is marked).
 */
import {
  Button,
  Card,
  Chip,
  Column,
  createMemo,
  createSignal,
  For,
  Icon,
  iii,
  type JSX,
  type JsonObject,
  ListRow,
  Page,
  type PageRef,
  Row,
  Scroll,
  Show,
  Spinner,
  StatusPanel,
  Switch,
  Text,
  TextField,
} from '@iii-dev/native-ui'
import { failureOf, storage } from '../api'
import { blank, entryOf, type Form, formOf, lacks, PRESETS, SYSTEMS, wrongName } from '../bucket-form'
import { buckets, readBuckets } from '../latest'
import { copyName } from '../names'
import { problemOf } from '../problem'
import { Trouble } from '../ui'

type Tried = { ok: boolean; headline: string; detail?: string }

const Section = (props: { title: string; children: JSX.Element }) => (
  <Column gap={10}>
    <Text role="smallStrong" tone="muted">
      {props.title}
    </Text>
    {props.children}
  </Column>
)

export function EditorPage(props: { page: PageRef }) {
  const { name, from, local } = props.page.params as { name?: string; from?: string; local?: boolean }
  const stored = local ? undefined : (name ?? from)
  const editing = !local && name !== undefined
  const [form, setForm] = createSignal<Form | null>(local ? blank('local', name) : null)
  const [was, setWas] = createSignal<JsonObject>({})
  const [failure, setFailure] = createSignal<ReturnType<typeof failureOf> | null>(null)
  const [tried, setTried] = createSignal<Tried | null>(null)
  const [busy, setBusy] = createSignal<'test' | 'save' | null>(null)
  const [touched, setTouched] = createSignal(false)

  const load = async (id: string) => {
    try {
      const { bucket } = await storage.bucket(id)
      const taken = (n: string) => !!buckets()?.some((b) => b.name === n)
      setWas(bucket)
      setForm(formOf(editing ? id : copyName(id, taken), bucket))
      setFailure(null)
    } catch (why) {
      setFailure(failureOf(why))
    }
  }
  if (stored) void load(stored)
  if (!buckets()) void readBuckets()

  const change = (patch: Partial<Form>) => {
    const f = form()
    if (!f) return
    setForm({ ...f, ...patch })
    setTouched(true)
    setTried(null)
  }
  const hasKeys = () =>
    Object.values(was()).some((v) => typeof v === 'string' && (v === '__redacted__' || /^(secret|env):\/\//.test(v)))
  const missing = createMemo(() => {
    const f = form()
    return f ? lacks(f, hasKeys()) : null
  })
  const taken = () => {
    const f = form()
    return !!f && f.name !== (editing ? name : undefined) && !!buckets()?.some((b) => b.name === f.name)
  }
  const wrong = () => {
    const f = form()
    if (!f?.name) return undefined
    return wrongName(f.name) ?? (taken() ? `There’s already a bucket called “${f.name}”.` : undefined)
  }

  const test = async () => {
    const f = form()
    if (!f) return
    setBusy('test')
    try {
      const r = await storage.test(entryOf(f, was()), stored)
      setTried(
        r.ok
          ? { ok: true, headline: 'It works', detail: `Reached and listed in ${r.latency_ms} ms.` }
          : {
              ok: false,
              headline: r.bucket_missing ? 'The bucket isn’t there' : 'It didn’t work',
              ...(r.message ? { detail: r.message } : {}),
            },
      )
    } catch (why) {
      setTried({ ok: false, headline: 'It didn’t work', detail: failureOf(why).message })
    } finally {
      setBusy(null)
    }
  }
  const save = async () => {
    const f = form()
    if (!f || missing() || taken()) return
    setBusy('save')
    try {
      const r = await storage.save({
        name: f.name,
        bucket: entryOf(f, was()),
        ...(editing && name ? { previous_name: name } : {}),
        ...(f.create ? { create_bucket: true } : {}),
      })
      await readBuckets()
      if (r.error) {
        setTried({ ok: false, headline: 'Saved, but it doesn’t work yet', detail: r.error })
        setTouched(false)
      } else iii.nav.pop(props.page, { saved: r.name })
    } catch (why) {
      setTried({ ok: false, headline: 'Not saved', detail: failureOf(why).message })
    } finally {
      setBusy(null)
    }
  }

  return (
    <Page
      title={editing ? 'Edit bucket' : 'New bucket'}
      subtitle={editing ? name : undefined}
      testTag="editor"
      bottom={
        <Show when={form()}>
          <Row gap={8} padding={[12, 16, 12, 16]} align="center">
            <Text role="small" tone="secondary" weight={1} testTag="lacks">
              {touched() || editing ? (missing() ?? '') : ''}
            </Text>
            <Button
              testTag="test"
              loading={busy() === 'test'}
              enabled={!missing() && !busy()}
              onPress={() => void test()}
            >
              {busy() === 'test' ? 'Testing…' : 'Test bucket'}
            </Button>
            <Button
              testTag="save"
              kind="primary"
              loading={busy() === 'save'}
              enabled={!missing() && !taken() && !busy() && (touched() || !editing)}
              onPress={() => void save()}
            >
              Save
            </Button>
          </Row>
        </Show>
      }
    >
      <Show
        when={form()}
        fallback={
          <Show when={stored} fallback={<Pick onPick={(s) => setForm(blank(s))} />}>
            <Show
              when={failure()}
              fallback={
                <Column weight={1} align="center" justify="center">
                  <Spinner testTag="loading" />
                </Column>
              }
            >
              {(f) => (
                <Trouble
                  of={problemOf(f(), stored ?? '')}
                  onDo={(r) => (r === 'again' ? void load(stored ?? '') : iii.nav.pop(props.page))}
                />
              )}
            </Show>
          </Show>
        }
      >
        {(f) => (
          <Scroll weight={1} gap={24} padding={[16, 16, 24, 16]}>
            <Section title="Name">
              <TextField
                testTag="name"
                value={f().name}
                placeholder="acme-media"
                hint="What agents and people call it."
                error={wrong()}
                autocorrect={false}
                onChange={(v: string) => change({ name: v })}
              />
            </Section>
            <Show when={f().system === 'local'}>
              <Section title="Folder">
                <TextField
                  testTag="bucket-id"
                  value={f().bucket}
                  placeholder={f().name || 'acme-media'}
                  hint="Inside the folder that Storage keeps on this engine."
                  mono
                  autocorrect={false}
                  onChange={(v: string) => change({ bucket: v })}
                />
              </Section>
            </Show>
            <Show when={f().system !== 'local'}>
              <Section title="Connection">
                <Show when={f().system === 'compatible' && !editing}>
                  <Row gap={8} wrap>
                    <For each={PRESETS}>
                      {(p) => (
                        <Chip
                          text={p.label}
                          selected={f().endpoint === p.endpoint}
                          onPress={() => change({ endpoint: p.endpoint, region: p.region, pathStyle: p.pathStyle })}
                        />
                      )}
                    </For>
                  </Row>
                </Show>
                <Show when={f().system === 'r2'}>
                  <TextField
                    testTag="account"
                    label="Account ID"
                    value={f().account}
                    mono
                    autocorrect={false}
                    onChange={(v: string) => change({ account: v })}
                  />
                </Show>
                <TextField
                  testTag="bucket-id"
                  label="Bucket at the provider"
                  value={f().bucket}
                  placeholder={f().name}
                  mono
                  autocorrect={false}
                  onChange={(v: string) => change({ bucket: v })}
                />
                <Show when={f().system === 's3' || f().system === 'compatible'}>
                  <TextField
                    testTag="region"
                    label="Region"
                    value={f().region}
                    mono
                    autocorrect={false}
                    onChange={(v: string) => change({ region: v })}
                  />
                </Show>
                <Show when={f().system === 'compatible'}>
                  <TextField
                    testTag="endpoint"
                    label="Address"
                    value={f().endpoint}
                    keyboard="url"
                    mono
                    onChange={(v: string) => change({ endpoint: v })}
                  />
                  <Switch
                    label="Bucket in the path of the address"
                    checked={f().pathStyle}
                    onChange={(v: boolean) => change({ pathStyle: v })}
                  />
                </Show>
              </Section>
              <Section title="Keys">
                <KeysPlace has={hasKeys()} aws={f().system === 's3'} />
              </Section>
              <Show when={f().system !== 'gcs'}>
                <Switch
                  testTag="create"
                  label="Create the bucket if it doesn’t exist"
                  checked={f().create}
                  onChange={(v: boolean) => change({ create: v })}
                />
              </Show>
            </Show>
            <Switch
              testTag="read-only"
              label="Read only"
              checked={f().readOnly}
              onChange={(v: boolean) => change({ readOnly: v })}
            />
            <Show when={tried()}>
              {(t) => (
                <StatusPanel
                  testTag="tried"
                  variant={t().ok ? 'success' : 'alert'}
                  headline={t().headline}
                  detail={t().detail}
                />
              )}
            </Show>
          </Scroll>
        )}
      </Show>
    </Page>
  )
}

/** Where the keys go: the catalogue's private field takes this place, and the script still never reads one. */
const KeysPlace = (props: { has: boolean; aws: boolean }) => (
  <Card testTag="keys" padding={12} gap={6}>
    <Row gap={8} align="center">
      <Icon name="lock-keyhole" size={16} />
      <Text role="strong">{props.has ? 'Its keys stay as they are' : 'No keys yet'}</Text>
    </Row>
    <Text role="small" tone="secondary">
      {props.has
        ? 'This page can’t change them yet.'
        : props.aws
          ? 'Without keys it uses the AWS credentials of the machine this engine runs on.'
          : 'This page can’t take them yet.'}
    </Text>
  </Card>
)

const Pick = (props: { onPick(system: (typeof SYSTEMS)[number]['id']): void }) => (
  <Scroll weight={1} gap={8} padding={[16, 0, 16, 0]}>
    <Text role="heading" padding={[0, 16, 8, 16]}>
      Choose a storage system
    </Text>
    <For each={SYSTEMS}>
      {(s) => (
        <ListRow
          testTag={`system-${s.id}`}
          title={s.title}
          subtitle={s.words}
          icon={s.icon}
          chevron
          onPress={() => props.onPick(s.id)}
        />
      )}
    </For>
  </Scroll>
)
