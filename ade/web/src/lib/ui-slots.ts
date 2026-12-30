/**
 * Slot registries for injectable UI — plain versioned arrays read with
 * `useSyncExternalStore`, so host components re-render exactly when a
 * script (re)registers. Registration happens through the loader's
 * per-script `host` (lib/ui-loader.tsx); components consume the `use*`
 * hooks.
 */

import { useMemo, useSyncExternalStore } from 'react'
import type {
  ComposerActionRegistration,
  ComposerControlRegistration,
  ConfigFormLayout,
  ConfigFormProps,
  ContextSectionRegistration,
  FunctionCallRenderer,
  MachineDescription,
  MentionRendererRegistration,
  MessageBlockRendererRegistration,
  ObserverActivityRenderer,
  OverlayRegistration,
  PageRegistration,
  ProviderConfigFormProps,
  SessionChipRegistration,
  SessionTurnSummaryRegistration,
} from '@/types/injectable-ui'

export interface RegisteredPage extends PageRegistration {
  /** First segment of the owning script's path — the `data-iii-ui` scope. */
  scope: string
  /** The owning script's asset path. */
  path: string
}

export interface RegisteredRenderer {
  renderer: FunctionCallRenderer
  scope: string
  path: string
}

export interface RegisteredObserverActivityRenderer {
  renderer: ObserverActivityRenderer
  scope: string
  path: string
}

export interface RegisteredConfigForm {
  /** The configuration id this form overrides (exact match). */
  configurationId: string
  /** Pre-wrapped by the loader (scope element + ErrorBoundary). */
  component: React.ComponentType<ConfigFormProps>
  /** Host-owned layout for the form region. */
  layout: ConfigFormLayout
  scope: string
  path: string
}

export interface RegisteredProviderConfigForm {
  /** Exact llm-router provider id this form overrides. */
  providerId: string
  /** Pre-wrapped by the loader (scope element + ErrorBoundary). */
  component: React.ComponentType<ProviderConfigFormProps>
  scope: string
  path: string
}

export interface RegisteredSessionChip extends SessionChipRegistration {
  scope: string
  path: string
}

export interface RegisteredSessionTurnSummary
  extends SessionTurnSummaryRegistration {
  scope: string
  path: string
}

export interface RegisteredContextSection extends ContextSectionRegistration {
  scope: string
  path: string
  /** Numbers each registration, so a replaced one renders afresh. */
  registrationId: number
}

/** The Context panel's own sections, in their default order. */
/**
 * The Context panel's own sections in their default order (chat-projects
 * D11): the agent's finished Checklists, then the common ones every
 * surface shows — Subagents, Pull requests and issues, Links, Attachments,
 * Images — then the ADE's own.
 */
export const CONTEXT_PANEL_GROUPS = [
  'checklists',
  'sidechats',
  'subagents',
  'prs',
  'links',
  'attachments',
  'images',
  'tracking',
  'project',
  'changes',
  'tickets',
  'observers',
] as const

export interface RegisteredComposerAction extends ComposerActionRegistration {
  scope: string
  path: string
}

export interface RegisteredComposerControl extends ComposerControlRegistration {
  scope: string
  path: string
}

export interface RegisteredOverlay extends OverlayRegistration {
  scope: string
  path: string
}

/** `render` comes pre-wrapped by the loader (scope element + ErrorBoundary). */
export interface RegisteredMessageBlockRenderer
  extends MessageBlockRendererRegistration {
  scope: string
  path: string
}

/** Unwrapped: the preview card scopes it and falls back to the generic card. */
export interface RegisteredMentionRenderer extends MentionRendererRegistration {
  scope: string
  path: string
}

interface Store<T> {
  subscribe(listener: () => void): () => void
  get(): readonly T[]
  /** Append; returns a remover for exactly this entry. */
  add(entry: T): () => void
}

interface ValueStore<T> {
  subscribe(listener: () => void): () => void
  get(): T
  set(value: T): void
}

function createStore<T>(): Store<T> {
  let snapshot: readonly T[] = []
  const listeners = new Set<() => void>()
  const emit = () => {
    for (const l of [...listeners]) l()
  }
  return {
    subscribe(listener) {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    get() {
      return snapshot
    },
    add(entry) {
      snapshot = [...snapshot, entry]
      emit()
      let removed = false
      return () => {
        if (removed) return
        removed = true
        snapshot = snapshot.filter((e) => e !== entry)
        emit()
      }
    },
  }
}

function createValueStore<T>(initialValue: T): ValueStore<T> {
  let value = initialValue
  const listeners = new Set<() => void>()
  return {
    subscribe(listener) {
      listeners.add(listener)
      return () => listeners.delete(listener)
    },
    get() {
      return value
    },
    set(nextValue) {
      if (nextValue === value) return
      value = nextValue
      for (const listener of [...listeners]) listener()
    },
  }
}

export type UiAssetsStatus = 'loading' | 'ready' | 'unavailable'

const pagesStore = createStore<RegisteredPage>()
const renderersStore = createStore<RegisteredRenderer>()
const observerActivityRenderersStore =
  createStore<RegisteredObserverActivityRenderer>()
const configFormsStore = createStore<RegisteredConfigForm>()
const providerConfigFormsStore = createStore<RegisteredProviderConfigForm>()
const sessionChipsStore = createStore<RegisteredSessionChip>()
const sessionTurnSummariesStore = createStore<RegisteredSessionTurnSummary>()
const contextSectionsStore = createStore<RegisteredContextSection>()
let lastContextSectionRegistration = 0
const composerActionsStore = createStore<RegisteredComposerAction>()
const composerControlsStore = createStore<RegisteredComposerControl>()
const overlaysStore = createStore<RegisteredOverlay>()
const mentionRenderersStore = createStore<RegisteredMentionRenderer>()
const messageBlockRenderersStore = createStore<RegisteredMessageBlockRenderer>()

/**
 * What a loaded script says and changes as it goes: one value per script and
 * key, the last script to load first in line. A script that is replaced takes
 * only its own with it, so the number of the one that took over stays.
 */
interface Said<T> {
  owner: object
  key: string
  value: T
}
const NOTHING_SAID: readonly never[] = []
function say<T>(
  store: ValueStore<readonly Said<T>[]>,
  owner: object,
  key: string,
  value: T | null,
): void {
  const said = store.get()
  const mine = said.find((s) => s.owner === owner && s.key === key)
  if (mine?.value === (value ?? undefined)) return
  if (value === null) store.set(said.filter((s) => s !== mine))
  else if (mine) store.set(said.map((s) => (s === mine ? { ...s, value } : s)))
  else store.set([...said, { owner, key, value }])
}
const pageNeedsStore = createValueStore<readonly Said<number>[]>(NOTHING_SAID)
const machineStore =
  createValueStore<readonly Said<MachineDescription>[]>(NOTHING_SAID)

/** `host.pages.needs`: how many things on a page need the person. */
export function setPageNeeds(
  owner: object,
  pageId: string,
  count: number | null,
): void {
  const whole = Math.floor(count ?? 0)
  say(pageNeedsStore, owner, pageId, whole > 0 ? whole : null)
}

/** `host.machine.describe`: which computer this is. */
export function describeMachine(
  owner: object,
  machine: MachineDescription | null,
): void {
  say(machineStore, owner, '', machine?.name.trim() ? machine : null)
}

/** The script is gone, and what it said with it. */
export function forgetSaid(owner: object): void {
  for (const store of [pageNeedsStore, machineStore] as ValueStore<
    readonly Said<unknown>[]
  >[]) {
    if (store.get().some((s) => s.owner === owner))
      store.set(store.get().filter((s) => s.owner !== owner))
  }
}

/** Page id → how many things on it need the person. */
export function usePageNeeds(): ReadonlyMap<string, number> {
  const said = useSyncExternalStore(
    pageNeedsStore.subscribe,
    pageNeedsStore.get,
    pageNeedsStore.get,
  )
  return useMemo(() => new Map(said.map((s) => [s.key, s.value])), [said])
}

export function useMachine(): MachineDescription | null {
  const said = useSyncExternalStore(
    machineStore.subscribe,
    machineStore.get,
    machineStore.get,
  )
  return said.at(-1)?.value ?? null
}
const uiAssetsStatusStore = createValueStore<UiAssetsStatus>('unavailable')
const workerPagesOffStore = createValueStore(false)

/** What every place that misses a worker page says while they are off. */
export const WORKER_PAGES_OFF = {
  title: 'Worker pages are off on this engine',
  description: 'To load them, open Engines and turn on Trust this engine.',
} as const

/**
 * Register an extension page. Duplicate `id`: last registration wins in
 * `getExtPage` lookups (a `console.warn` names both paths); entries render
 * in registration order in the nav.
 */
export function registerExtPage(entry: RegisteredPage): () => void {
  const duplicate = pagesStore.get().find((p) => p.id === entry.id)
  if (duplicate && duplicate.path !== entry.path) {
    console.warn(
      `[iii-ui] duplicate extension page id '${entry.id}' — ` +
        `'${entry.path}' overrides '${duplicate.path}'`,
    )
  }
  return pagesStore.add(entry)
}

export function registerExtRenderer(entry: RegisteredRenderer): () => void {
  return renderersStore.add(entry)
}

export function registerExtObserverActivityRenderer(
  entry: RegisteredObserverActivityRenderer,
): () => void {
  return observerActivityRenderersStore.add(entry)
}

/** Duplicate configuration id: last registration wins in lookups. */
export function registerExtConfigForm(entry: RegisteredConfigForm): () => void {
  const duplicate = configFormsStore
    .get()
    .find((f) => f.configurationId === entry.configurationId)
  if (duplicate && duplicate.path !== entry.path) {
    console.warn(
      `[iii-ui] duplicate config-form override for '${entry.configurationId}' — ` +
        `'${entry.path}' overrides '${duplicate.path}'`,
    )
  }
  return configFormsStore.add(entry)
}

/** Duplicate provider id: last registration wins in lookups. */
export function registerExtProviderConfigForm(
  entry: RegisteredProviderConfigForm,
): () => void {
  const duplicate = providerConfigFormsStore
    .get()
    .find((form) => form.providerId === entry.providerId)
  if (duplicate && duplicate.path !== entry.path) {
    console.warn(
      `[iii-ui] duplicate provider config-form override for '${entry.providerId}' — ` +
        `'${entry.path}' overrides '${duplicate.path}'`,
    )
  }
  return providerConfigFormsStore.add(entry)
}

/** Duplicate chip id: last registration wins in `useExtSessionChips`. */
export function registerExtSessionChip(
  entry: RegisteredSessionChip,
): () => void {
  const duplicate = sessionChipsStore.get().find((c) => c.id === entry.id)
  if (duplicate && duplicate.path !== entry.path) {
    console.warn(
      `[iii-ui] duplicate session chip id '${entry.id}' — ` +
        `'${entry.path}' overrides '${duplicate.path}'`,
    )
  }
  return sessionChipsStore.add(entry)
}

/** Duplicate summary id: last registration wins in chat footer lookups. */
export function registerExtSessionTurnSummary(
  entry: RegisteredSessionTurnSummary,
): () => void {
  const duplicate = sessionTurnSummariesStore
    .get()
    .find((summary) => summary.id === entry.id)
  if (duplicate && duplicate.path !== entry.path) {
    console.warn(
      `[iii-ui] duplicate session turn-summary id '${entry.id}' - ` +
        `'${entry.path}' overrides '${duplicate.path}'`,
    )
  }
  return sessionTurnSummariesStore.add(entry)
}

/** Duplicate action id: last registration wins in the composer toolbar. */
export function registerExtComposerAction(
  entry: RegisteredComposerAction,
): () => void {
  const duplicate = composerActionsStore
    .get()
    .find((action) => action.id === entry.id)
  if (duplicate && duplicate.path !== entry.path) {
    console.warn(
      `[iii-ui] duplicate composer action id '${entry.id}' - ` +
        `'${entry.path}' overrides '${duplicate.path}'`,
    )
  }
  return composerActionsStore.add(entry)
}

/** Duplicate control id: last registration wins in the composer footer. */
export function registerExtComposerControl(
  entry: RegisteredComposerControl,
): () => void {
  const duplicate = composerControlsStore
    .get()
    .find((control) => control.id === entry.id)
  if (duplicate && duplicate.path !== entry.path) {
    console.warn(
      `[iii-ui] duplicate composer control id '${entry.id}' - ` +
        `'${entry.path}' overrides '${duplicate.path}'`,
    )
  }
  return composerControlsStore.add(entry)
}

/** Duplicate overlay id: last registration wins in the overlay layer. */
export function registerExtOverlay(entry: RegisteredOverlay): () => void {
  const duplicate = overlaysStore.get().find((o) => o.id === entry.id)
  if (duplicate && duplicate.path !== entry.path) {
    console.warn(
      `[iii-ui] duplicate overlay id '${entry.id}' - ` +
        `'${entry.path}' overrides '${duplicate.path}'`,
    )
  }
  return overlaysStore.add(entry)
}

/** Duplicate provider: last registration wins in lookups. */
export function registerExtMentionRenderer(
  entry: RegisteredMentionRenderer,
): () => void {
  const duplicate = mentionRenderersStore
    .get()
    .find((renderer) => renderer.provider === entry.provider)
  if (duplicate && duplicate.path !== entry.path) {
    console.warn(
      `[iii-ui] duplicate mention renderer for '@${entry.provider}' - ` +
        `'${entry.path}' overrides '${duplicate.path}'`,
    )
  }
  return mentionRenderersStore.add(entry)
}

/** Duplicate tag: last registration wins in `useExtMessageBlockRenderers`. */
export function registerExtMessageBlockRenderer(
  entry: RegisteredMessageBlockRenderer,
): () => void {
  const duplicate = messageBlockRenderersStore
    .get()
    .find((renderer) => renderer.tag === entry.tag)
  if (duplicate && duplicate.path !== entry.path) {
    console.warn(
      `[iii-ui] duplicate message block renderer for '<${entry.tag}>' - ` +
        `'${entry.path}' overrides '${duplicate.path}'`,
    )
  }
  return messageBlockRenderersStore.add(entry)
}

export function getExtPages(): readonly RegisteredPage[] {
  return pagesStore.get()
}

export function getExtObserverActivityRenderers(): readonly RegisteredObserverActivityRenderer[] {
  return observerActivityRenderersStore.get()
}

/**
 * Resolves `true` once a page with `id` is registered — at once when it
 * already is — or `false` after `timeoutMs`. A worker that just connected
 * registers its pages only when the console has loaded its script.
 */
export function whenExtPage(id: string, timeoutMs: number): Promise<boolean> {
  if (getExtPage(id)) return Promise.resolve(true)
  return new Promise((resolve) => {
    const finish = (found: boolean) => {
      clearTimeout(timer)
      unsubscribe()
      resolve(found)
    }
    const unsubscribe = pagesStore.subscribe(() => {
      if (getExtPage(id)) finish(true)
    })
    const timer = setTimeout(() => finish(false), timeoutMs)
  })
}

/** Last registration wins for duplicate ids. */
export function getExtPage(id: string): RegisteredPage | undefined {
  const pages = pagesStore.get()
  for (let i = pages.length - 1; i >= 0; i--) {
    if (pages[i].id === id) return pages[i]
  }
  return undefined
}

function dedupeOverlays(
  overlays: readonly RegisteredOverlay[],
): readonly RegisteredOverlay[] {
  const byId = new Map<string, RegisteredOverlay>()
  for (const overlay of overlays) byId.set(overlay.id, overlay)
  return [...byId.values()]
}

/** Floating overlays deduplicated by id; last registration wins. */
export function getExtOverlays(): readonly RegisteredOverlay[] {
  return dedupeOverlays(overlaysStore.get())
}

export function useExtOverlays(): readonly RegisteredOverlay[] {
  const overlays = useSyncExternalStore(
    overlaysStore.subscribe,
    overlaysStore.get,
    () => EMPTY,
  )
  return useMemo(() => dedupeOverlays(overlays), [overlays])
}

/** The injected form override for one configuration id (last wins). */
export function getExtConfigForm(
  configurationId: string,
  fallbackConfigurationId?: string,
): RegisteredConfigForm | undefined {
  const forms = configFormsStore.get()
  for (const candidate of [configurationId, fallbackConfigurationId]) {
    if (!candidate) continue
    for (let i = forms.length - 1; i >= 0; i--) {
      if (forms[i].configurationId === candidate) return forms[i]
    }
  }
  return undefined
}

/** The injected form override for one model provider (last wins). */
export function getExtProviderConfigForm(
  providerId: string,
): RegisteredProviderConfigForm | undefined {
  const forms = providerConfigFormsStore.get()
  for (let i = forms.length - 1; i >= 0; i--) {
    if (forms[i].providerId === providerId) return forms[i]
  }
  return undefined
}

export function getUiAssetsStatus(): UiAssetsStatus {
  return uiAssetsStatusStore.get()
}

export function setUiAssetsStatus(status: UiAssetsStatus): void {
  uiAssetsStatusStore.set(status)
}

/** Whether this tab leaves out its engine's worker pages (lib/ui-loader.tsx). */
export function getWorkerPagesOff(): boolean {
  return workerPagesOffStore.get()
}

export function setWorkerPagesOff(off: boolean): void {
  workerPagesOffStore.set(off)
}

export function useWorkerPagesOff(): boolean {
  return useSyncExternalStore(
    workerPagesOffStore.subscribe,
    workerPagesOffStore.get,
    workerPagesOffStore.get,
  )
}

export function isExtConfigFormPending(
  status: UiAssetsStatus,
  form: RegisteredConfigForm | undefined,
): boolean {
  return status === 'loading' && form === undefined
}

const EMPTY: readonly never[] = []

/** The renderer a worker registered for `@<provider>` (the latest wins). */
export function useExtMentionRenderer(
  provider: string,
): RegisteredMentionRenderer | undefined {
  const renderers = useSyncExternalStore(
    mentionRenderersStore.subscribe,
    mentionRenderersStore.get,
    () => EMPTY,
  )
  return useMemo(() => {
    for (let i = renderers.length - 1; i >= 0; i--) {
      if (renderers[i].provider === provider) return renderers[i]
    }
    return undefined
  }, [renderers, provider])
}

function messageBlockRenderersByTag(
  renderers: readonly RegisteredMessageBlockRenderer[],
): ReadonlyMap<string, RegisteredMessageBlockRenderer> {
  return new Map(renderers.map((renderer) => [renderer.tag, renderer]))
}

/** Message-block renderers by tag; last registration wins. */
export function getExtMessageBlockRenderers(): ReadonlyMap<
  string,
  RegisteredMessageBlockRenderer
> {
  return messageBlockRenderersByTag(messageBlockRenderersStore.get())
}

/**
 * Message-block renderers by tag, the last registration winning. Memoized on
 * the store snapshot, so the lookup holds while the transcript re-renders per
 * streamed token.
 */
export function useExtMessageBlockRenderers(): ReadonlyMap<
  string,
  RegisteredMessageBlockRenderer
> {
  const renderers = useSyncExternalStore(
    messageBlockRenderersStore.subscribe,
    messageBlockRenderersStore.get,
    () => EMPTY,
  )
  return useMemo(() => messageBlockRenderersByTag(renderers), [renderers])
}

export function useExtPages(): readonly RegisteredPage[] {
  return useSyncExternalStore(pagesStore.subscribe, pagesStore.get, () => EMPTY)
}

export function useExtRenderers(): readonly RegisteredRenderer[] {
  return useSyncExternalStore(
    renderersStore.subscribe,
    renderersStore.get,
    () => EMPTY,
  )
}

export function useExtObserverActivityRenderers(): readonly RegisteredObserverActivityRenderer[] {
  return useSyncExternalStore(
    observerActivityRenderersStore.subscribe,
    observerActivityRenderersStore.get,
    () => EMPTY,
  )
}

/** All injected worker configuration forms, in registration order. */
export function useExtConfigForms(): readonly RegisteredConfigForm[] {
  return useSyncExternalStore(
    configFormsStore.subscribe,
    configFormsStore.get,
    () => EMPTY,
  )
}

function dedupeSessionChips(
  chips: readonly RegisteredSessionChip[],
): readonly RegisteredSessionChip[] {
  const byId = new Map<string, RegisteredSessionChip>()
  for (const chip of chips) byId.set(chip.id, chip)
  return [...byId.values()]
}

/** Session chips deduplicated by id — last registration wins. */
export function getExtSessionChips(): readonly RegisteredSessionChip[] {
  return dedupeSessionChips(sessionChipsStore.get())
}

/**
 * Session chips in registration order, deduplicated by id (last
 * registration wins, matching the pages slot). Memoized on the store
 * snapshot so consumers get a stable array between registrations —
 * ChatView renders per streamed token, and its chip memo must hold.
 */
export function useExtSessionChips(): readonly RegisteredSessionChip[] {
  const chips = useSyncExternalStore(
    sessionChipsStore.subscribe,
    sessionChipsStore.get,
    () => EMPTY,
  )
  return useMemo(() => dedupeSessionChips(chips), [chips])
}

function dedupeSessionTurnSummaries(
  summaries: readonly RegisteredSessionTurnSummary[],
): readonly RegisteredSessionTurnSummary[] {
  const byId = new Map<string, RegisteredSessionTurnSummary>()
  for (const summary of summaries) byId.set(summary.id, summary)
  return [...byId.values()]
}

/** Footer turn summaries deduplicated by id; last registration wins. */
export function getExtSessionTurnSummaries(): readonly RegisteredSessionTurnSummary[] {
  return dedupeSessionTurnSummaries(sessionTurnSummariesStore.get())
}

export function useExtSessionTurnSummaries(): readonly RegisteredSessionTurnSummary[] {
  const summaries = useSyncExternalStore(
    sessionTurnSummariesStore.subscribe,
    sessionTurnSummariesStore.get,
    () => EMPTY,
  )
  return useMemo(() => dedupeSessionTurnSummaries(summaries), [summaries])
}

/**
 * Duplicate section id: last registration wins in the Context panel. The
 * panel's own ids are refused: a worker cannot replace them.
 */
export function registerExtContextSection(
  entry: Omit<RegisteredContextSection, 'registrationId'>,
): () => void {
  if ((CONTEXT_PANEL_GROUPS as readonly string[]).includes(entry.id)) {
    console.warn(
      `[iii-ui] context section id '${entry.id}' from '${entry.path}' is ` +
        "one of the panel's own; it is ignored",
    )
    return () => {}
  }
  const duplicate = contextSectionsStore
    .get()
    .find((section) => section.id === entry.id)
  if (duplicate && duplicate.path !== entry.path) {
    console.warn(
      `[iii-ui] duplicate context section id '${entry.id}' - ` +
        `'${entry.path}' overrides '${duplicate.path}'`,
    )
  }
  lastContextSectionRegistration += 1
  return contextSectionsStore.add({
    ...entry,
    registrationId: lastContextSectionRegistration,
  })
}

/** Workers' Context panel sections deduplicated by id; last registration wins. */
export function useExtContextSections(): readonly RegisteredContextSection[] {
  const sections = useSyncExternalStore(
    contextSectionsStore.subscribe,
    contextSectionsStore.get,
    () => EMPTY,
  )
  return useMemo(() => {
    const byId = new Map<string, RegisteredContextSection>()
    for (const section of sections) byId.set(section.id, section)
    return [...byId.values()]
  }, [sections])
}

function dedupeComposerActions(
  actions: readonly RegisteredComposerAction[],
): readonly RegisteredComposerAction[] {
  const byId = new Map<string, RegisteredComposerAction>()
  for (const action of actions) byId.set(action.id, action)
  return [...byId.values()]
}

/** Composer toolbar actions deduplicated by id; last registration wins. */
export function getExtComposerActions(): readonly RegisteredComposerAction[] {
  return dedupeComposerActions(composerActionsStore.get())
}

/** Told whenever a composer action registers or leaves. */
export function subscribeExtComposerActions(listener: () => void): () => void {
  return composerActionsStore.subscribe(listener)
}

function dedupeComposerControls(
  controls: readonly RegisteredComposerControl[],
): readonly RegisteredComposerControl[] {
  const byId = new Map<string, RegisteredComposerControl>()
  for (const control of controls) byId.set(control.id, control)
  return [...byId.values()]
}

/** Composer footer controls deduplicated by id; last registration wins. */
export function getExtComposerControls(): readonly RegisteredComposerControl[] {
  return dedupeComposerControls(composerControlsStore.get())
}

/** Composer footer controls deduplicated by id; last registration wins. */
export function useExtComposerControls(): readonly RegisteredComposerControl[] {
  const controls = useSyncExternalStore(
    composerControlsStore.subscribe,
    composerControlsStore.get,
    () => EMPTY,
  )
  return useMemo(() => dedupeComposerControls(controls), [controls])
}

export function useExtComposerActions(): readonly RegisteredComposerAction[] {
  const actions = useSyncExternalStore(
    composerActionsStore.subscribe,
    composerActionsStore.get,
    () => EMPTY,
  )
  return useMemo(() => dedupeComposerActions(actions), [actions])
}

/** The injected form override for one configuration id (last wins). */
export function useExtConfigForm(
  configurationId: string,
  fallbackConfigurationId?: string,
): RegisteredConfigForm | undefined {
  const forms = useExtConfigForms()
  for (const candidate of [configurationId, fallbackConfigurationId]) {
    if (!candidate) continue
    for (let i = forms.length - 1; i >= 0; i--) {
      if (forms[i].configurationId === candidate) return forms[i]
    }
  }
  return undefined
}

/** The injected form override for one model provider (last wins). */
export function useExtProviderConfigForm(
  providerId: string,
): RegisteredProviderConfigForm | undefined {
  const forms = useSyncExternalStore(
    providerConfigFormsStore.subscribe,
    providerConfigFormsStore.get,
    () => EMPTY,
  )
  for (let i = forms.length - 1; i >= 0; i--) {
    if (forms[i].providerId === providerId) return forms[i]
  }
  return undefined
}

/**
 * Initial injected assets must settle before a consumer can distinguish
 * "there is no override" from "the override has not loaded yet".
 */
export function useUiAssetsStatus(): UiAssetsStatus {
  return useSyncExternalStore(
    uiAssetsStatusStore.subscribe,
    uiAssetsStatusStore.get,
    () => 'unavailable',
  )
}
