import { Info } from '@iii-workers/icons'
import { useEffect, useState } from 'react'
import { ChatSettingsSheet } from '../src/components/chat/ChatSettingsSheet'
import '../src/components/chat/conversation-design.css'
import {
  ModelPicker,
  type ModelPickerProps,
} from '../src/components/chat/ModelPicker'
import { PermissionModePicker } from '../src/components/permissions/PermissionModePicker'
import type { ModelOption, SpeedLevel, ThinkingLevel } from '../src/types/chat'

const query = new URLSearchParams(window.location.search)
const EFFORTS = ['low', 'medium', 'high', 'xhigh'].map((effort) => ({ effort }))
// `levels` gives every model these instead.
const optionDescriptors: ModelOption['optionDescriptors'] = query.has('levels')
  ? [
      {
        id: 'effort',
        label: 'Reasoning',
        type: 'select',
        role: 'reasoning',
        options: (query.get('levels') ?? '').split(',').map((label) => ({
          id: label.toLowerCase(),
          label,
          description: 'Keep working on long-running tasks',
        })),
      },
      ...(query.has('fast')
        ? [{ id: 'fastMode', label: 'Fast', type: 'boolean' as const }]
        : []),
    ]
  : undefined

const PROVIDERS = [
  ['acme', 'Acme', 14],
  ['borealis', 'Borealis', 9],
  ['cobalt', 'Cobalt', 3],
] as const

const options: ModelOption[] = PROVIDERS.flatMap(([id, name, count]) =>
  Array.from({ length: count }, (_, index) => ({
    id: `${id}::model-${index + 1}`,
    // `long` gives every model a name that doesn't fit a row.
    label: `${name} model ${index + 1}${query.has('long') ? ' with a name that is much longer than its row is wide' : ''}`,
    // Every third model has a fixed effort, so the effort row changes too.
    ...(index % 3 === 2
      ? { supportsThinking: false }
      : { supportsThinking: true, reasoningEfforts: EFFORTS }),
    speeds: [{ speed: 'fast' }],
    optionDescriptors,
  })),
)

const providers = [
  ...PROVIDERS.map(([id, name]) => ({
    id,
    display_name: name,
    supports_model_listing: true,
    credential_env_var: `${id.toUpperCase()}_API_KEY`,
    configured: true,
    available: true,
  })),
  {
    id: 'dune',
    display_name: 'Dune',
    supports_model_listing: true,
    credential_env_var: 'DUNE_API_KEY',
    configured: false,
    available: true,
  },
]

/**
 * The console's own picker on made-up models. `at` puts the trigger near the
 * top, where the popup has no room above it (`top`); holds its left edge, so a
 * longer label moves its right one (`left`); lets it fill the row, as a form
 * field does (`wide`); shows the phone's chat settings (`sheet`); or puts it
 * in the phone composer's row (`bar`), with the agent's button for `agent`, or
 * in the row of a composer in a pane (`row`), between all the others' buttons.
 */
export function ConsolePicker({ at }: { at: string }) {
  const [value, setValue] = useState(query.get('model') ?? 'acme::model-1')
  const [effort, setEffort] = useState<ThinkingLevel>(
    query.get('effort') ?? 'medium',
  )
  const [speed, setSpeed] = useState<SpeedLevel>(
    query.has('fast') ? 'fast' : 'standard',
  )
  const [modelOptions, setModelOptions] = useState<
    ModelPickerProps['modelOptions']
  >(query.has('fast') ? [{ id: 'fastMode', value: true }] : undefined)
  // `ask` opens the picker on those words, as a command in the chat does.
  const ask = query.get('ask')
  const [openRequest, setOpenRequest] = useState(0)
  useEffect(() => {
    if (ask !== null) setOpenRequest(1)
  }, [ask])
  if (at === 'sheet') {
    return (
      <ChatSettingsSheet
        open
        onOpenChange={() => {}}
        model={value}
        modelOptions={options}
        permissionMode="manual"
        thinkingLevel={effort}
        onModelChange={setValue}
        onThinkingLevelChange={setEffort}
        onPermissionModeChange={() => {}}
      />
    )
  }
  if (at === 'bar') {
    // The sizes are those of the composer on a phone, under a finger.
    return (
      <main className="@container pt-120">
        <div className="composer-shell mx-3">
          <div className="composer-mobile-toolbar flex min-w-0 flex-nowrap items-center gap-2 px-2 pb-2">
            <span className="size-8 shrink-0" />
            {query.has('agent') ? (
              <button
                type="button"
                className="composer-agent-trigger w-11 shrink-0"
              />
            ) : null}
            <ModelPicker
              value={value}
              options={options}
              providers={providers}
              thinkingLevel={effort}
              onChange={setValue}
              onThinkingLevelChange={setEffort}
              showRefresh={false}
              triggerAppearance="subtle"
              className="composer-mobile-model min-w-0 shrink"
            />
            <span className="min-w-2 flex-1" />
            <span className="size-9 shrink-0" />
            <span className="size-8 shrink-0" />
          </div>
        </div>
      </main>
    )
  }
  if (at === 'row') {
    return (
      <main
        className="@container pt-120"
        style={{ width: 'var(--pane, 100%)' }}
      >
        <div className="composer-shell">
          <div className="composer-desktop-toolbar flex min-w-0 items-center gap-1 px-2 pb-2">
            <div className="flex flex-1 items-center gap-1">
              {['Attach', 'Notes'].map((name) => (
                <button
                  key={name}
                  type="button"
                  aria-label={name}
                  className="size-8 shrink-0"
                />
              ))}
              {/* As wide as the real ones, and folding where they do. */}
              <span
                className="composer-fold flex shrink-0"
                data-fold="controls"
              >
                <button type="button" className="flex h-8 gap-1.5 px-2 text-sm">
                  <Info className="size-4" />
                  <span className="composer-fold-label">Jev</span>
                </button>
              </span>
              <span className="composer-fold flex shrink-0" data-fold="agent">
                <button
                  type="button"
                  className="composer-agent-trigger flex items-center gap-1.5 px-2"
                >
                  <Info className="size-4" />
                  <span className="composer-agent-label">Agent</span>
                </button>
              </span>
              <span
                className="composer-fold flex shrink-0 items-center"
                data-fold="permissions"
              >
                <PermissionModePicker
                  value={query.has('manual') ? 'manual' : 'auto'}
                  onChange={() => {}}
                />
              </span>
            </div>
            <div className="flex min-w-0 items-center justify-end gap-1">
              <ModelPicker
                value={value}
                options={options}
                providers={providers}
                thinkingLevel={effort}
                onChange={setValue}
                onThinkingLevelChange={setEffort}
                speed={speed}
                onSpeedChange={setSpeed}
                modelOptions={modelOptions}
                onModelOptionsChange={setModelOptions}
                showRefresh={false}
                triggerAppearance="subtle"
                className="min-w-0 shrink"
              />
              <button
                type="button"
                aria-label="Dictate"
                className="size-8 shrink-0"
              />
              <button
                type="button"
                aria-label="Send"
                className="size-8 shrink-0"
              />
            </div>
          </div>
        </div>
      </main>
    )
  }
  return (
    <main
      className={`flex h-dvh p-4 ${at === 'top' ? 'items-start' : 'items-end'} ${at === 'left' ? 'pl-120' : 'justify-end'}`}
    >
      <ModelPicker
        value={value}
        options={options}
        providers={providers}
        thinkingLevel={effort}
        onChange={setValue}
        onThinkingLevelChange={setEffort}
        speed={speed}
        onSpeedChange={setSpeed}
        modelOptions={modelOptions}
        onModelOptionsChange={setModelOptions}
        showRefresh={false}
        openRequest={openRequest}
        openQuery={ask ?? undefined}
        triggerAppearance={at === 'wide' ? 'default' : 'subtle'}
        className={at === 'wide' ? 'w-full' : undefined}
      />
    </main>
  )
}
