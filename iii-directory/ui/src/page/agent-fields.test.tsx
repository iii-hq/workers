import { isValidElement, type ReactElement, type ReactNode } from 'react'
import { describe, expect, it, vi } from 'vitest'
import {
  AgentFormSkeleton,
  COMPOSER_PLACEHOLDER_MAX_CHARS,
  parseReasoningEfforts,
  withComposerPlaceholder,
} from './agent-fields'
// @ts-expect-error Vite exposes source files imported with the raw query.
import agentFieldsSource from './agent-fields.tsx?raw'
import { frontmatterBody, readFrontmatterField } from './frontmatter'

vi.mock('@iii-dev/console-ui', () => ({
  Skeleton: (props: Record<string, unknown>) => <span {...props} />,
}))

function classesIn(node: ReactNode): string[] {
  if (Array.isArray(node)) return node.flatMap(classesIn)
  if (!isValidElement(node)) return []
  const element = node as ReactElement<Record<string, unknown>>
  if (typeof element.type === 'function') {
    const Component = element.type as (props: Record<string, unknown>) => ReactNode
    return classesIn(Component(element.props))
  }
  const props = element.props as { className?: string; children?: ReactNode }
  return [props.className ?? '', ...classesIn(props.children)]
}

describe('AgentFormSkeleton', () => {
  it('matches the visible agent page: identity header, tab strip, settings list', () => {
    const tree = AgentFormSkeleton()
    const props = tree.props as { 'aria-label'?: string }
    const classes = classesIn(tree)

    expect(props['aria-label']).toBe('Loading agent')
    expect(classes).toContain('t-skel-skeleton')
    expect(classes).toContain('dir-agent-head')
    expect(classes).toContain('dir-agent-tabs-skeleton')
    expect(classes).toContain('dir-agent-settings')
    // Model, Based on, Composer example, Hide from the new-chat list.
    expect(classes.filter((name) => name === 'dir-agent-setting')).toHaveLength(4)
  })
})

describe('the efforts of a model in the agent form', () => {
  // Prevents: "Default (Medium)" on an agent that runs at its base's high.
  it('leaves out which one is the model\'s own, since an unset effort is inherited first', () => {
    const row = [{ effort: 'low' }, { effort: 'medium', description: ' Balanced ', default: true }]
    expect(parseReasoningEfforts(row)).toEqual([{ effort: 'low' }, { effort: 'medium', description: 'Balanced' }])
  })
})

describe('composer example field', () => {
  const draft = '---\nname: Helper\ndescription: "Helps."\nhidden: true\n---\nYou help.\n'

  it('writes a YAML-safe value and keeps every other key and the body', () => {
    const next = withComposerPlaceholder(draft, 'Example: add a task, then "done"')
    expect(readFrontmatterField(next, ['composer_placeholder']).value).toBe('Example: add a task, then "done"')
    expect(readFrontmatterField(next, ['name']).value).toBe('Helper')
    expect(readFrontmatterField(next, ['hidden']).value).toBe('true')
    expect(frontmatterBody(next)).toBe(frontmatterBody(draft))
  })

  it('drops the key when cleared, so the chat uses its generic hint', () => {
    const withValue = withComposerPlaceholder(draft, 'Example: one')
    for (const blank of ['', '   ']) {
      const cleared = withComposerPlaceholder(withValue, blank)
      expect(readFrontmatterField(cleared, ['composer_placeholder']).present).toBe(false)
      expect(readFrontmatterField(cleared, ['name']).value).toBe('Helper')
    }
  })

  it('caps input at the server limit and keeps an accessible label', () => {
    expect(COMPOSER_PLACEHOLDER_MAX_CHARS).toBe(200)
    expect(agentFieldsSource).toContain('maxLength={COMPOSER_PLACEHOLDER_MAX_CHARS}')
    expect(agentFieldsSource).toMatch(/>\s*Composer example\s*<\/label>/)
    expect(agentFieldsSource).toContain('aria-describedby=')
  })
})

describe('AgentForm layout', () => {
  const formSource = agentFieldsSource.slice(agentFieldsSource.indexOf('export function AgentForm'))

  it('lists the four profile settings as label + control rows', () => {
    expect(formSource).toContain('className="dir-agent-settings"')
    expect(formSource.match(/className="dir-agent-setting"/g)).toHaveLength(4)
    for (const label of [/>Model<\/span>/, />Based on<\/span>/, />\s*Composer example\s*<\/label>/]) {
      expect(formSource).toMatch(label)
    }
    // The model picker stretches to its cell; Based on is the agent picker popover.
    expect(formSource.match(/className="dir-agent-picker"/g)).toHaveLength(1)
    expect(formSource).toContain('<BasedOnPicker')
  })

  it('splits the agent into Overview, Instructions, Skills and Functions tabs', () => {
    for (const tab of ['overview', 'prompt', 'skills', 'functions']) {
      expect(formSource).toContain(`<ShadcnTabsTrigger value="${tab}">`)
      expect(formSource).toContain(`<ShadcnTabsContent value="${tab}"`)
    }
  })

  it('names the Hidden switch by its visible label and describes it with the hint', () => {
    expect(formSource).toMatch(/<Switch\s+id=\{`\$\{fieldId\}-hidden`\}/)
    expect(formSource).toMatch(/htmlFor=\{`\$\{fieldId\}-hidden`\}/)
    expect(formSource).toMatch(/aria-describedby=\{`\$\{fieldId\}-hidden-hint`\}/)
    expect(formSource).toMatch(/id=\{`\$\{fieldId\}-hidden-hint`\}/)
  })
})

describe('AgentForm loading', () => {
  it('keeps the skeleton and form mounted for the reveal transition', () => {
    const formSource = agentFieldsSource.slice(agentFieldsSource.indexOf('export function AgentForm'))

    expect(formSource).not.toContain('if (catalogsLoading) return <AgentFormSkeleton />')
    expect(formSource).toContain("catalogsLoading ? '' : ' is-revealed'")
    expect(formSource).toContain('className="t-skel-content"')
    expect(formSource).toContain('inert={catalogsLoading}')
  })
})

describe('AgentForm creation', () => {
  const createSource = agentFieldsSource.slice(agentFieldsSource.indexOf('function AgentCreateView'))

  it('hands a new agent the creation form instead of the tabbed editor', () => {
    const formSource = agentFieldsSource.slice(agentFieldsSource.indexOf('export function AgentForm'))
    expect(formSource).toContain('if (creating) {')
    expect(formSource).toContain('<AgentCreateView')
    // The shared marks, never a per-file icon table.
    expect(agentFieldsSource).toContain("from '@iii-dev/console-ui/agent-symbol'")
    expect(agentFieldsSource).not.toContain('LucideIcon')
  })

  it('starts at a labelled name with its file name under it, and a description marked optional', () => {
    expect(createSource).toMatch(/htmlFor=\{`\$\{fieldId\}-name`\}/)
    expect(createSource).toContain('nameInputRef.current?.focus()')
    expect(createSource).toContain('aria-invalid={nameUnusable || undefined}')
    expect(createSource).toContain('`agents/${derived}.md`')
    expect(createSource).toMatch(/Description <span className="dir-create-optional">Optional<\/span>/)
  })

  it('walks Identity, Instructions and Setup as steps, with the templates on the first', () => {
    expect(agentFieldsSource).toContain("{ id: 'identity', label: 'Identity' }")
    expect(agentFieldsSource).toContain("{ id: 'instructions', label: 'Instructions' }")
    expect(agentFieldsSource).toContain("{ id: 'setup', label: 'Setup' }")
    expect(createSource).toContain('aria-current={state === \'current\' ? \'step\' : undefined}')
    expect(createSource).toContain('AGENT_STARTERS.map(')
    expect(createSource).toContain('aria-pressed={starter?.id === option.id}')
    expect(createSource).toContain('className="dir-create-starter-desc"')
    for (const label of ['Model', 'Skills', 'Functions', 'Based on', 'In the chat']) {
      expect(createSource).toContain(`label="${label}"`)
    }
  })

  it('keeps Back, Next and one Create action on the foot; Next and Create wait for a usable name', () => {
    expect(createSource).toContain('const nameOk = nameTyped && !nameUnusable')
    expect(createSource).toContain('const canCreate = nameOk && !saving')
    expect(createSource).toContain('disabled={!nameOk || saving} onClick={() => goTo(stepIndex + 1)}')
    expect(createSource).toContain('disabled={!canCreate} onClick={onSave}')
    expect(createSource).toContain("saving ? 'Creating…' : saveError ? 'Try again' : 'Create agent'")
    expect(createSource).toContain("role={saveError ? 'alert' : 'status'}")
    expect(createSource).toContain("'Add a name to go on.'")
    expect(createSource).toContain("if (!target || (index > 0 && !nameOk)) return")
  })
})

describe('AvatarPicker', () => {
  const pickerSource = agentFieldsSource.slice(
    agentFieldsSource.indexOf('function AvatarPicker'),
    agentFieldsSource.indexOf('/** Grow a textarea'),
  )

  it('lists every mark with its name and a No icon action, and never a colour', () => {
    expect(pickerSource).toContain('AGENT_SYMBOL_OPTIONS.map(')
    expect(pickerSource).toContain('className="dir-ui-af-avatar-option-label">{option.label}')
    expect(pickerSource).toContain('No icon')
    expect(pickerSource).toContain('aria-haspopup="dialog"')
    expect(pickerSource).not.toMatch(/colou?r/i)
    expect(agentFieldsSource).not.toContain('data-color')
  })
})

describe('AgentForm identity', () => {
  it('shows the name and line as text, with one pencil that opens the edit dialog', () => {
    const formSource = agentFieldsSource.slice(agentFieldsSource.indexOf('export function AgentForm'))
    expect(formSource).toContain('<h2 className="dir-agent-title">')
    expect(formSource).toContain('label="Edit name and description"')
    expect(formSource).toContain('<EditIdentityDialog')
    expect(agentFieldsSource).not.toContain('InlineTextField')
  })

  it('edits in a dialog with Name, an optional Description, Cancel and Done', () => {
    const dialogSource = agentFieldsSource.slice(
      agentFieldsSource.indexOf('function EditIdentityDialog'),
      agentFieldsSource.indexOf('/** The system prompt is the profile'),
    )
    expect(dialogSource).toContain('<ShadcnDialogTitle>Edit agent</ShadcnDialogTitle>')
    expect(dialogSource).toContain('<ShadcnInput')
    expect(dialogSource).toContain('<ShadcnTextarea')
    expect(dialogSource).toContain('disabled={!valid}')
    expect(dialogSource).toContain('onApply({ name: draftName.trim(), description: draftDescription.trim() })')
  })
})
