/**
 * Custom configuration form for the `iii-directory` configuration entry —
 * registered through `host.configForms`, replacing the console's generic
 * configuration surface with a worker-owned interface.
 *
 * The form edits the working draft via `onChange`; dirty tracking,
 * save/reset, and error mapping stay host-owned (the console's SaveBar
 * below the form drives `configuration::set`). Mirrors SkillsConfig
 * (workers/iii-directory/src/config.rs): skills_folder,
 * local_skills_folder, agent profile/skill roots, registry_url, timeouts,
 * filtering, auto-download, function search, search hints, and registry search.
 */

import {
  Chip,
  type ConfigFormProps,
  Input,
  type JsonValue,
  Select,
  SettingsList,
  SettingsRow,
  SettingsSection,
  StatusPanel,
  Switch,
} from '@iii-dev/console-ui'
import { useEffect, useRef, useState } from 'react'
import {
  booleanWithDefault,
  FUNCTION_SEARCH_MODE_OPTIONS,
  type FunctionSearchMode,
  functionSearchModeWithDefault,
  JUDGE_QUESTION_OPTIONS,
  type JudgeQuestion,
  judgeQuestionWithDefault,
  semanticModeNeedsModel,
  withFunctionSearchMode,
  withoutRetiredKeys,
} from './model'

type JsonObject = { [key: string]: JsonValue }

function asObject(v: JsonValue | undefined): JsonObject {
  return v && typeof v === 'object' && !Array.isArray(v) ? { ...v } : {}
}

function asString(v: JsonValue | undefined): string {
  return typeof v === 'string' ? v : ''
}

/** Fields from `SkillsConfig::topology()` — changing them needs a worker
 * restart (the hot-reload path refuses them). */
const TOPOLOGY_FIELDS = new Set([
  'skills_folder',
  'local_skills_folder',
  'agents_folder',
  'agents_skills_folder',
  'auto_download',
  'function_search_model_path',
])

const INLINE_ERROR_POINTERS = new Set([
  '/skills_folder',
  '/local_skills_folder',
  '/agents_folder',
  '/global_agents_folder',
  '/agents_skills_folder',
  '/global_agents_skills_folder',
  '/registry_url',
  '/download_timeout_ms',
  '/registry_cache_ttl_ms',
  '/filter_unregistered',
  '/auto_download',
  '/inject_hint',
  '/hint_min_workers',
  '/registry_search',
  '/function_search_mode',
  '/function_search_judge_timeout_ms',
  '/function_search_judge_min_relevance',
  '/function_search_judge_side_lane_min_relevance',
  '/function_search_judge_question',
  '/function_search_judge_choice_min_probability',
  '/function_search_model_path',
  '/function_search_model_download',
])

export function DirectoryConfigForm(props: ConfigFormProps) {
  const value = asObject(props.value)
  const unassociatedErrors = [...(props.errors?.entries() ?? [])].filter(
    ([pointer]) => !INLINE_ERROR_POINTERS.has(pointer),
  )

  const commit = (next: JsonObject) => props.onChange(withoutRetiredKeys(next))

  const setString = (field: string, raw: string) => {
    const next = { ...value }
    if (raw === '') delete next[field]
    else next[field] = raw
    commit(next)
  }

  const setNumber = (field: string, raw: string) => {
    const next = { ...value }
    if (raw.trim() === '') delete next[field]
    else if (!Number.isNaN(Number(raw))) next[field] = Number(raw)
    commit(next)
  }

  const setBool = (field: string, checked: boolean) => {
    commit({ ...value, [field]: checked })
  }

  const setFunctionSearchMode = (mode: FunctionSearchMode) => {
    commit(withFunctionSearchMode(value, mode))
  }

  // Each explicit form owns the field markup, so it also honors deep-link
  // focus requests from global Settings.
  const rootRef = useRef<HTMLDivElement | null>(null)
  useEffect(() => {
    const field = props.focusField?.[0]
    if (!field || !rootRef.current) return
    const target = rootRef.current.querySelector<HTMLElement>(`[data-field="${CSS.escape(field)}"]`)
    target?.scrollIntoView({ block: 'center' })
    const focusable = target?.matches('input, button, [tabindex]')
      ? target
      : target?.querySelector<HTMLElement>('input, button, [tabindex]')
    focusable?.focus()
  }, [props.focusField])

  return (
    <div className="dir-ui-form" ref={rootRef}>
      <SettingsSection
        title="Content locations"
        description="Choose the project and user-level folders scanned for skills and reusable agent profiles."
      >
        <SettingsList>
          <TextField
            field="skills_folder"
            label="Skills folder"
            placeholder="skills"
            hint="Global root scanned by every read and used for downloads. Paths may be absolute, start with ~/, or be relative to III_COMPOSE_DIR."
            value={asString(value.skills_folder)}
            onChange={setString}
            errors={props.errors}
          />
          <TextField
            field="local_skills_folder"
            label="Local skills folder"
            placeholder="skills/iii"
            hint="Project-scoped overrides relative to III_COMPOSE_DIR. A namespace here takes precedence over the global folder."
            value={asString(value.local_skills_folder)}
            onChange={setString}
            errors={props.errors}
          />
          <TextField
            field="agents_folder"
            label="Agent profiles folder"
            placeholder="agents"
            hint="Read-write root for reusable agent profile Markdown files."
            value={asString(value.agents_folder)}
            onChange={setString}
            errors={props.errors}
          />
          <TextField
            field="global_agents_folder"
            label="Global agent profiles folder"
            placeholder="~/.iii/agents"
            hint="User-level profiles shared by every project. A project profile with the same ID takes precedence."
            value={asString(value.global_agents_folder)}
            onChange={setString}
            errors={props.errors}
          />
          <TextField
            field="agents_skills_folder"
            label="External agent skills folder"
            placeholder=".agents/skills"
            hint="Project-level, read-only skills scanned as <skill>/SKILL.md relative to III_COMPOSE_DIR."
            value={asString(value.agents_skills_folder)}
            onChange={setString}
            errors={props.errors}
          />
          <TextField
            field="global_agents_skills_folder"
            label="Global external agent skills folder"
            placeholder="~/.agents/skills"
            hint="User-level, read-only skills shared by every project. Project and iii skill roots take precedence."
            value={asString(value.global_agents_skills_folder)}
            onChange={setString}
            errors={props.errors}
          />
        </SettingsList>
      </SettingsSection>

      <SettingsSection
        title="Worker registry"
        description="Configure downloads, registry requests, and cached responses."
      >
        <SettingsList>
          <TextField
            field="registry_url"
            label="Registry URL"
            placeholder="https://api.workers.iii.dev"
            hint="Registry used by download and proxy functions."
            value={asString(value.registry_url)}
            onChange={setString}
            errors={props.errors}
          />
          <NumberField
            field="download_timeout_ms"
            label="Download timeout (ms)"
            placeholder="60000"
            hint="Applies to each HTTP request or git clone and to registry proxy requests."
            value={value.download_timeout_ms}
            onChange={setNumber}
            errors={props.errors}
          />
          <NumberField
            field="registry_cache_ttl_ms"
            label="Registry cache TTL (ms)"
            placeholder="60000"
            hint="How long registry list and info responses stay cached in process. Set to 0 to disable caching."
            value={value.registry_cache_ttl_ms}
            onChange={setNumber}
            errors={props.errors}
          />
          <CheckField
            field="registry_search"
            label="Include installable workers"
            hint="Search the private workers registry and include matching workers under installable results."
            checked={booleanWithDefault(value.registry_search, true)}
            onChange={setBool}
            errors={props.errors}
          />
        </SettingsList>
      </SettingsSection>

      <SettingsSection
        title="Skill availability"
        description="Control which installed content is visible and how new workers acquire their skills."
      >
        <SettingsList>
          <CheckField
            field="filter_unregistered"
            label="Hide skills from uninstalled workers"
            hint="Show only namespaces that match a registered worker. Turn this off to include everything on disk."
            checked={booleanWithDefault(value.filter_unregistered, true)}
            onChange={setBool}
            errors={props.errors}
          />
          <CheckField
            field="auto_download"
            label="Download skills when workers connect"
            hint="Download a connecting worker's missing skill bundle, and reconcile missing bundles at startup."
            checked={booleanWithDefault(value.auto_download, true)}
            onChange={setBool}
            errors={props.errors}
          />
        </SettingsList>
      </SettingsSection>

      <SettingsSection
        title="Function search"
        description="Choose how function contracts are ranked. Mode changes and decision model options apply without restarting iii-directory."
      >
        <SettingsList>
          <SearchModeField
            value={functionSearchModeWithDefault(value.function_search_mode)}
            modelPath={value.function_search_model_path}
            onChange={setFunctionSearchMode}
            errors={props.errors}
          />
          <NumberField
            field="function_search_judge_timeout_ms"
            label="Decision model timeout (ms)"
            placeholder="3000"
            hint="1–30000 ms for all decision model requests in one search, excluding Hybrid fallback and registry requests. A search that misses it, or a decision model that is not running or fails, falls back to Hybrid (Lexical without the model); a valid empty result stays empty. Local judges take longer: with laya or SemIf as the judge's provider, about 6000 ms keeps the slowest searches judged. The provider is chosen in the judge worker settings; its model and credentials live in the provider's worker (judge-typesafe, judge-semif, judge-laya)."
            min={1}
            max={30000}
            step={1}
            value={value.function_search_judge_timeout_ms}
            onChange={setNumber}
            errors={props.errors}
          />
          <NumberField
            field="function_search_judge_min_relevance"
            label="Decision model minimum relevance"
            placeholder="0.5"
            hint="Finite value from 0 to 1, inclusive. Higher values admit fewer functions. The default 0.5 is a starting point for calibration."
            max={1}
            step="any"
            inputMode="decimal"
            value={value.function_search_judge_min_relevance}
            onChange={setNumber}
            errors={props.errors}
          />
          <NumberField
            field="function_search_judge_side_lane_min_relevance"
            label="Decision model minimum relevance for skills and observers"
            placeholder="0.3"
            hint="Finite value from 0 to 1, inclusive, for the installed-skills and observers sections. Those documents score lower than functions for the same capability, so the default 0.3 sits under the function floor."
            max={1}
            step="any"
            inputMode="decimal"
            value={value.function_search_judge_side_lane_min_relevance}
            onChange={setNumber}
            errors={props.errors}
          />
          <JudgeQuestionField
            value={judgeQuestionWithDefault(value.function_search_judge_question)}
            onChange={(question) => commit({ ...value, function_search_judge_question: question })}
            errors={props.errors}
          />
          <NumberField
            field="function_search_judge_choice_min_probability"
            label="Choice minimum probability"
            placeholder="0.1"
            hint="With one choice per capability (and in a tournament's final round), the best function is always kept and every other one needs this probability. Measured: 0.05–0.1 kept a correct function in every test search with both JEV and SemIf."
            max={1}
            step="any"
            inputMode="decimal"
            value={value.function_search_judge_choice_min_probability}
            onChange={setNumber}
            errors={props.errors}
          />
          <TextField
            field="function_search_model_path"
            label="Semantic model directory"
            placeholder="not set — e.g. ~/.cache/iii/all-MiniLM-L6-v2-<revision>"
            hint="Directory holding the pinned MiniLM bundle for Hybrid and the decision model's fallback (default under ~/.cache/iii). If unavailable, fallback uses Lexical. Changing this path requires a worker restart."
            value={asString(value.function_search_model_path)}
            onChange={setString}
            errors={props.errors}
          />
          <CheckField
            field="function_search_model_download"
            label="Download the model on first run"
            hint="When Hybrid or Decision model is on and the bundle is missing at startup, fetch the pinned files from Hugging Face once, each verified by length and SHA-256. Turn off for air-gapped stacks."
            checked={booleanWithDefault(value.function_search_model_download, true)}
            onChange={setBool}
            errors={props.errors}
          />
        </SettingsList>
      </SettingsSection>

      <SettingsSection
        title="Search guidance"
        description="Decide when the model receives a hint about directory search."
      >
        <SettingsList>
          <CheckField
            field="inject_hint"
            label="Inject the search hint"
            hint="Bind the directory::pre-generate hook. When off, the model finds search_functions only through normal discovery."
            checked={booleanWithDefault(value.inject_hint, false)}
            onChange={setBool}
            errors={props.errors}
          />
          <NumberField
            field="hint_min_workers"
            label="Minimum worker surface"
            placeholder="2"
            hint="Inject the hint only when the session exposes at least this many distinct non-engine workers. Set to 0 to hint on every surface."
            value={value.hint_min_workers}
            onChange={setNumber}
            errors={props.errors}
          />
        </SettingsList>
      </SettingsSection>

      {props.errors && props.errors.size > 0 ? (
        <div role="alert">
          <StatusPanel
            variant="alert"
            headline={
              props.errors.size === 1
                ? 'There is 1 configuration error. Review the highlighted setting.'
                : `There are ${props.errors.size} configuration errors. Review the highlighted settings.`
            }
            detail={
              unassociatedErrors.length > 0
                ? unassociatedErrors.map(([pointer, message]) => (
                    <div key={pointer || message}>
                      {pointer ? `${pointer}: ` : ''}
                      {message}
                    </div>
                  ))
                : undefined
            }
          />
        </div>
      ) : null}
    </div>
  )
}

function describedBy(...ids: Array<string | undefined>): string | undefined {
  const value = ids.filter(Boolean).join(' ')
  return value || undefined
}

function FieldLabel({ field, htmlFor, label }: { field: string; htmlFor: string; label: React.ReactNode }) {
  return (
    <label className="dir-ui-config-label" htmlFor={htmlFor}>
      {label}
      {TOPOLOGY_FIELDS.has(field) ? <Chip tone="warning">Restart required</Chip> : null}
    </label>
  )
}

function fieldError(field: string, errors: ConfigFormProps['errors']) {
  return errors?.get(`/${field}`)
}

function fieldPresentation(field: string, hint: string | undefined, errors: ConfigFormProps['errors']) {
  const id = `dir-cfg-${field}`
  const descriptionId = hint ? `${id}-description` : undefined
  const error = fieldError(field, errors)
  const errorId = error ? `${id}-error` : undefined
  return {
    id,
    description: hint ? <span id={descriptionId}>{hint}</span> : undefined,
    meta: error ? (
      <span className="dir-ui-config-error" id={errorId}>
        {error}
      </span>
    ) : undefined,
    describedBy: describedBy(descriptionId, errorId),
    invalid: Boolean(error),
  }
}

function TextField({
  field,
  label,
  placeholder,
  hint,
  value,
  onChange,
  errors,
}: {
  field: string
  label: string
  placeholder: string
  hint?: string
  value: string
  onChange: (field: string, raw: string) => void
  errors?: ConfigFormProps['errors']
}) {
  const presentation = fieldPresentation(field, hint, errors)
  return (
    <SettingsRow
      data-field={field}
      label={<FieldLabel field={field} htmlFor={presentation.id} label={label} />}
      description={presentation.description}
      meta={presentation.meta}
      control={
        <Input
          id={presentation.id}
          name={field}
          className="dir-ui-config-control"
          type="text"
          value={value}
          placeholder={placeholder}
          spellCheck={false}
          autoComplete="off"
          aria-label={label}
          aria-invalid={presentation.invalid || undefined}
          aria-describedby={presentation.describedBy}
          onChange={(next) => onChange(field, next)}
        />
      }
    />
  )
}

function NumberField({
  field,
  label,
  placeholder,
  hint,
  min = 0,
  max,
  step,
  inputMode = 'numeric',
  value,
  onChange,
  errors,
}: {
  field: string
  label: string
  placeholder: string
  hint?: string
  min?: number
  max?: number
  step?: number | 'any'
  inputMode?: 'numeric' | 'decimal'
  value: JsonValue | undefined
  onChange: (field: string, raw: string) => void
  errors?: ConfigFormProps['errors']
}) {
  const presentation = fieldPresentation(field, hint, errors)
  // Keep intermediate text (e.g. 0.10) until commit; converting each
  // keystroke to a number drops zeros before the next digit arrives.
  const [draft, setDraft] = useState<string | null>(null)
  useEffect(() => setDraft(null), [value])
  return (
    <SettingsRow
      data-field={field}
      label={<FieldLabel field={field} htmlFor={presentation.id} label={label} />}
      description={presentation.description}
      meta={presentation.meta}
      control={
        <Input
          id={presentation.id}
          name={field}
          className="dir-ui-config-control dir-ui-config-number"
          type="number"
          min={min}
          max={max}
          step={step}
          inputMode={inputMode}
          value={draft ?? (typeof value === 'number' ? String(value) : '')}
          placeholder={placeholder}
          aria-label={label}
          aria-invalid={presentation.invalid || undefined}
          aria-describedby={presentation.describedBy}
          onChange={setDraft}
          onBlur={() => {
            if (draft === null) return
            onChange(field, draft)
            setDraft(null)
          }}
          onKeyDown={(event) => {
            if (event.key === 'Enter') event.currentTarget.blur()
          }}
        />
      }
    />
  )
}

function SearchModeField({
  value,
  modelPath,
  onChange,
  errors,
}: {
  value: FunctionSearchMode
  modelPath: JsonValue | undefined
  onChange: (mode: FunctionSearchMode) => void
  errors?: ConfigFormProps['errors']
}) {
  const field = 'function_search_mode'
  const hint = 'Decision model (default) ranks with the decision model whenever it is running and otherwise behaves as Hybrid. Hybrid fuses BM25 with the local semantic model. Lexical uses BM25.'
  const presentation = fieldPresentation(field, hint, errors)
  const needsModel = semanticModeNeedsModel(value, modelPath)
  const noticeId = needsModel ? `${presentation.id}-model-notice` : undefined
  const modeLabel = FUNCTION_SEARCH_MODE_OPTIONS.find((option) => option.value === value)?.label
  const notice = needsModel ? (
    <span className="dir-ui-config-notice" id={noticeId}>
      <Chip tone="warning">Model required</Chip>
      <span>
        {modeLabel} requires a local semantic model, but the model directory is cleared. Set it below (or remove the
        override to use the default bundle) and restart iii-directory; searches use lexical fallback until then.
      </span>
    </span>
  ) : null

  return (
    <SettingsRow
      data-field={field}
      label={<FieldLabel field={field} htmlFor={presentation.id} label="Function search mode" />}
      description={presentation.description}
      meta={
        presentation.meta || notice ? (
          <>
            {presentation.meta}
            {notice}
          </>
        ) : undefined
      }
      control={
        <Select<FunctionSearchMode>
          id={presentation.id}
          name={field}
          data-field={field}
          className="dir-ui-config-control dir-ui-config-select"
          value={value}
          options={[...FUNCTION_SEARCH_MODE_OPTIONS]}
          aria-label="Function search mode"
          aria-invalid={presentation.invalid || undefined}
          aria-describedby={describedBy(presentation.describedBy, noticeId)}
          sheetTitle="Function search mode"
          sheetDescription="Choose the ranking lane used by directory::search_functions."
          onChange={onChange}
        />
      }
    />
  )
}

function JudgeQuestionField({
  value,
  onChange,
  errors,
}: {
  value: JudgeQuestion
  onChange: (question: JudgeQuestion) => void
  errors?: ConfigFormProps['errors']
}) {
  const field = 'function_search_judge_question'
  const hint =
    'How the decision model is asked about each capability. Choice asks one question over the 16-function Hybrid shortlist and lets the functions compete (16× fewer questions than yes/no). A decision model that advertises a context window under 4096 tokens (Laya) is handled automatically under Choice: it plays a tournament over the whole catalog, with compact options (function id and the first eight words of its description), because the shortlist\'s near-duplicates confuse it. SemIf and hosted decision models (Jev) keep the shortlist. Tournament skips the shortlist for any decision model: compact rounds over the whole catalog (groups of 128 with three survivors each; 16 with one winner each for small-window decision models; never more than the model’s advertised option limit), then a final Choice over the survivors with their full descriptions; it needs no local semantic model.'
  const presentation = fieldPresentation(field, hint, errors)
  return (
    <SettingsRow
      data-field={field}
      label={<FieldLabel field={field} htmlFor={presentation.id} label="Decision model question" />}
      description={presentation.description}
      meta={presentation.meta}
      control={
        <Select<JudgeQuestion>
          id={presentation.id}
          name={field}
          data-field={field}
          className="dir-ui-config-control dir-ui-config-select"
          value={value}
          options={[...JUDGE_QUESTION_OPTIONS]}
          aria-label="Decision model question"
          aria-invalid={presentation.invalid || undefined}
          aria-describedby={presentation.describedBy}
          sheetTitle="Decision model question"
          sheetDescription="Choose how directory::search_functions asks the decision model."
          onChange={onChange}
        />
      }
    />
  )
}

function CheckField({
  field,
  label,
  hint,
  checked,
  onChange,
  errors,
}: {
  field: string
  label: string
  hint?: string
  checked: boolean
  onChange: (field: string, checked: boolean) => void
  errors?: ConfigFormProps['errors']
}) {
  const presentation = fieldPresentation(field, hint, errors)
  return (
    <SettingsRow
      data-field={field}
      label={<FieldLabel field={field} htmlFor={presentation.id} label={label} />}
      description={presentation.description}
      meta={presentation.meta}
      layout="inline"
      control={
        <Switch
          id={presentation.id}
          checked={checked}
          aria-label={label}
          aria-invalid={presentation.invalid || undefined}
          aria-describedby={presentation.describedBy}
          onChange={(event) => onChange(field, event.currentTarget.checked)}
        />
      }
    />
  )
}
