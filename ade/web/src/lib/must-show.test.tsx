// @vitest-environment jsdom

/**
 * What a person has to see keeps its mark: a style may draw a marked control
 * differently, and a check can tell when it hides one.
 */
import { act, type ReactElement } from 'react'
import { createRoot, type Root } from 'react-dom/client'
import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { BackgroundList } from '@/components/chat/background/BackgroundTray'
import { Composer } from '@/components/chat/Composer'
import { FunctionCallCard } from '@/components/function-call/FunctionCallCard'
import { FilesystemAccessPrompt } from '@/components/permissions/FilesystemAccessPrompt'
import { FullModeConfirmDialog } from '@/components/permissions/FullModeConfirmDialog'
import { TooltipProvider } from '@/components/shadcn/tooltip'
import { Button } from '@/components/ui/Button'
import { Checkbox } from '@/components/ui/Checkbox'
import { ConfirmDialog } from '@/components/ui/ConfirmDialog'
import { Input } from '@/components/ui/Input'

let root: Root

beforeEach(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  vi.stubGlobal('matchMedia', () => ({
    matches: false,
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
  }))
  root = createRoot(document.body.appendChild(document.createElement('div')))
})

afterEach(async () => {
  await act(async () => root.unmount())
  document.body.innerHTML = ''
  vi.unstubAllGlobals()
})

const show = (element: ReactElement) =>
  act(async () => root.render(<TooltipProvider>{element}</TooltipProvider>))

/** What carries `mark` itself, by its accessible name or its text. */
const marked = (mark: string) =>
  [...document.querySelectorAll(`[data-iii-must-show="${mark}"]`)].map(
    (element) =>
      element.getAttribute('aria-label') ?? element.textContent?.trim(),
  )

const none = () => {}

it('marks a call that waits for approval, its sentence and its buttons', async () => {
  const card = (pendingApproval: boolean) => (
    <FunctionCallCard
      message={{
        id: 'm1',
        role: 'function-call',
        functionId: 'notes::update',
        input: { path: 'a' },
        pendingApproval,
        createdAt: 0,
      }}
      onApprove={none}
      onDeny={none}
      onAlwaysAllow={none}
    />
  )
  await show(card(true))
  const [whole, ...inside] = marked('approval')
  expect(whole).toContain('notes::update')
  expect(inside).toEqual([
    expect.stringContaining('Execution is paused until you approve or deny'),
    'approve',
    'deny',
    expect.stringMatching(/always/i),
  ])

  // Once it's answered, nothing waits for the person any more.
  await show(card(false))
  expect(marked('approval')).toEqual([])
})

it('marks the folder somebody asks for, and every answer', async () => {
  await show(<FilesystemAccessPrompt requestedRoot="/x" onResolve={none} />)
  expect(marked('approval')).toEqual([
    '/x',
    'allow once',
    'allow this session',
    'always allow…',
    'deny',
  ])
})

it('marks a question that asks for a confirmation, its text and its buttons', async () => {
  await show(
    <ConfirmDialog
      open
      onOpenChange={none}
      title="Delete conversation?"
      description="This cannot be undone."
      confirmLabel="Delete"
      onConfirm={none}
    />,
  )
  const [whole, ...inside] = marked('approval')
  expect(whole).toContain('Delete conversation?')
  expect(inside).toEqual([
    'Delete conversation?',
    'This cannot be undone.',
    'Cancel',
    'Delete',
  ])
})

it('marks the warning before full permissions, and its buttons', async () => {
  await show(
    <FullModeConfirmDialog open onOpenChange={none} onConfirm={none} />,
  )
  const [whole, ...inside] = marked('approval')
  expect(whole).toContain('Enable full')
  expect(inside).toEqual([
    expect.stringContaining('every function runs in this conversation'),
    'Cancel',
    'Enable full',
  ])
})

it('marks Stop, for an answer and for what runs in the background', async () => {
  await show(
    <>
      <Composer
        model="anthropic::claude-sonnet-5-5"
        modelOptions={[]}
        permissionMode="manual"
        thinkingLevel="default"
        onModelChange={none}
        onThinkingLevelChange={none}
        onPermissionModeChange={none}
        onSubmit={none}
        onStop={none}
        isStreaming
      />
      <BackgroundList
        items={[
          {
            id: 'b1',
            kind: 'shell',
            n: 1,
            toolCallId: 'toolu_1',
            command: 'npm run dev',
            description: 'Start the dev server',
            state: 'running',
            startedAtMs: 0,
            bytes: 0,
            lastLine: '',
          },
        ]}
        now={1000}
        onOpen={none}
        onStop={none}
        stopError={() => undefined}
      />
    </>,
  )
  // The message box draws its button for a phone and for a wide screen.
  expect(marked('stop')).toEqual([
    'stop generating',
    'stop generating',
    'Stop shell 1',
  ])
})

// The harness draws an agent's question with these, and marks each of them.
it('lets a worker mark the box, the field and the button a person sees', async () => {
  await show(
    <>
      <Checkbox data-iii-must-show="question" label="Blue" />
      <Input
        data-iii-must-show="question"
        aria-label="Your answer"
        value=""
        onChange={none}
      />
      <Button data-iii-must-show="question">Send</Button>
    </>,
  )
  const controls = [
    ...document.querySelectorAll('[data-iii-must-show="question"]'),
  ]
  expect(
    controls.map((control) => control.getAttribute('data-iii-part')),
  ).toEqual(['checkbox', 'input', 'button'])
  for (const control of controls)
    expect(control.closest('[aria-hidden="true"], [hidden]')).toBeNull()
})
