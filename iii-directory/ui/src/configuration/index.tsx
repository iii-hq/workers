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
  '/global_claude_skills_folder',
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
      <SettingsSection title="Content locations" description="Folders scanned for skills and agent profiles.">
        <SettingsList>
          <TextField
            field="skills_folder"
            label="Skills folder"
            placeholder="skills"
            hint="Main skills folder, also used for downloads. Relative paths start at III_COMPOSE_DIR."
            value={asString(value.skills_folder)}
            onChange={setString}
            errors={props.errors}
          />
          <TextField
            field="local_skills_folder"
            label="Local skills folder"
            placeholder="skills/iii"
            hint="Project skills. These win over the main folder."
            value={asString(value.local_skills_folder)}
            onChange={setString}
            errors={props.errors}
          />
          <TextField
            field="agents_folder"
            label="Agent profiles folder"
            placeholder="agents"
            hint="Where agent profiles are saved."
            value={asString(value.agents_folder)}
            onChange={setString}
            errors={props.errors}
          />
          <TextField
            field="global_agents_folder"
            label="Global agent profiles folder"
            placeholder="~/.iii/agents"
            hint="Profiles shared by every project. Project profiles win."
            value={asString(value.global_agents_folder)}
            onChange={setString}
            errors={props.errors}
          />
          <TextField
            field="agents_skills_folder"
            label="External agent skills folder"
            placeholder=".agents/skills"
            hint="Read-only project skills, as <skill>/SKILL.md."
            value={asString(value.agents_skills_folder)}
            onChange={setString}
            errors={props.errors}
          />
          <TextField
            field="global_agents_skills_folder"
            label="Global external agent skills folder"
            placeholder="~/.agents/skills"
            hint="Read-only skills shared by every project."
            value={asString(value.global_agents_skills_folder)}
            onChange={setString}
            errors={props.errors}
          />
          <TextField
            field="global_claude_skills_folder"
            label="Claude Code's skills folder"
            placeholder="~/.claude/skills"
            hint="Read-only. Its skills are there for iii's agents too. To leave them out, set it to null in the worker's configuration."
            value={asString(value.global_claude_skills_folder)}
            onChange={setString}
            errors={props.errors}
          />
        </SettingsList>
      </SettingsSection>

      <SettingsSection title="Worker registry">
        <SettingsList>
          <TextField
            field="registry_url"
            label="Registry URL"
            placeholder="https://api.workers.iii.dev"
            hint="Where workers and skills are downloaded from."
            value={asString(value.registry_url)}
            onChange={setString}
            errors={props.errors}
          />
          <NumberField
            field="download_timeout_ms"
            label="Download timeout (ms)"
            placeholder="60000"
            hint="Per request or git clone."
            value={value.download_timeout_ms}
            onChange={setNumber}
            errors={props.errors}
          />
          <NumberField
            field="registry_cache_ttl_ms"
            label="Registry cache TTL (ms)"
            placeholder="60000"
            hint="How long registry results stay cached. 0 turns caching off."
            value={value.registry_cache_ttl_ms}
            onChange={setNumber}
            errors={props.errors}
          />
          <CheckField
            field="registry_search"
            label="Include installable workers"
            hint="Also lists matching workers you can install."
            checked={booleanWithDefault(value.registry_search, true)}
            onChange={setBool}
            errors={props.errors}
          />
        </SettingsList>
      </SettingsSection>

      <SettingsSection title="Skill availability">
        <SettingsList>
          <CheckField
            field="filter_unregistered"
            label="Hide skills from uninstalled workers"
            hint="Shows only skills of installed workers."
            checked={booleanWithDefault(value.filter_unregistered, true)}
            onChange={setBool}
            errors={props.errors}
          />
          <CheckField
            field="auto_download"
            label="Download skills when workers connect"
            hint="Fetches missing skills when a worker connects and at startup."
            checked={booleanWithDefault(value.auto_download, true)}
            onChange={setBool}
            errors={props.errors}
          />
        </SettingsList>
      </SettingsSection>

      <SettingsSection title="Function search" description="How functions are ranked. Changes apply without a restart.">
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
            hint="1–30000 ms per search. On timeout or error, search falls back to Hybrid (Lexical without the model). Local models need about 6000 ms."
            min={1}
            max={30000}
            step={1}
            value={value.function_search_judge_timeout_ms}
            onChange={setNumber}
            errors={props.errors}
          />
          <NumberField
            field="function_search_judge_min_relevance"
            label="Minimum relevance"
            placeholder="0.5"
            hint="0 to 1. Higher admits fewer functions."
            max={1}
            step="any"
            inputMode="decimal"
            value={value.function_search_judge_min_relevance}
            onChange={setNumber}
            errors={props.errors}
          />
          <NumberField
            field="function_search_judge_side_lane_min_relevance"
            label="Minimum relevance for skills and observers"
            placeholder="0.3"
            hint="0 to 1. Keep it below the function minimum: these score lower."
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
            hint="The best function is always kept. Others need this probability. 0.05–0.1 works well."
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
            hint="Folder with the MiniLM model Hybrid uses. Without it, search is Lexical."
            value={asString(value.function_search_model_path)}
            onChange={setString}
            errors={props.errors}
          />
          <CheckField
            field="function_search_model_download"
            label="Download the model on first run"
            hint="Fetches the model from Hugging Face if it’s missing. Turn off for offline stacks."
            checked={booleanWithDefault(value.function_search_model_download, true)}
            onChange={setBool}
            errors={props.errors}
          />
        </SettingsList>
      </SettingsSection>

      <SettingsSection title="Search guidance">
        <SettingsList>
          <CheckField
            field="inject_hint"
            label="Add a search hint"
            hint="Tells the model it can search for functions."
            checked={booleanWithDefault(value.inject_hint, false)}
            onChange={setBool}
            errors={props.errors}
          />
          <NumberField
            field="hint_min_workers"
            label="Minimum workers for the hint"
            placeholder="2"
            hint="Hints only when a chat can reach this many workers. 0 always hints."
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
              props.errors.size === 1 ? '1 setting needs fixing.' : `${props.errors.size} settings need fixing.`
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
  const hint = 'Decision model falls back to Hybrid when it’s not running.'
  const presentation = fieldPresentation(field, hint, errors)
  const needsModel = semanticModeNeedsModel(value, modelPath)
  const noticeId = needsModel ? `${presentation.id}-model-notice` : undefined
  const modeLabel = FUNCTION_SEARCH_MODE_OPTIONS.find((option) => option.value === value)?.label
  const notice = needsModel ? (
    <span className="dir-ui-config-notice" id={noticeId}>
      <Chip tone="warning">Model required</Chip>
      <span>
        {modeLabel} requires a local semantic model, but no model folder is set. Set one below and restart
        iii-directory. Until then, search is Lexical.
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
          sheetDescription="How functions are ranked."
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
    'How the decision model compares functions. Small models like Laya play a tournament over the whole catalog.'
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
          sheetDescription="How the decision model compares functions."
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
