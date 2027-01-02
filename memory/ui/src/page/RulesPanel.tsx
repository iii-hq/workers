import {
  Badge,
  Button,
  CodeEditor,
  type CodeEditorHandle,
  EmptyState,
  Input,
  Panel,
  PanelHeader,
} from '@iii-dev/console-ui'
import { Plus, X } from '@iii-workers/icons'
import { useEffect, useRef, useState } from 'react'
import type { MemoryRule } from './memory-data'
import { baseAfterSave } from './rule-merge'
import { useDirtyDelta } from './widgets'

/**
 * The bank's markdown rules — injected whole into the system prompt of
 * every session using this bank. Each rule is a plain `.md` file on disk;
 * editing here and editing the file are equivalent. Saving empty content
 * removes a rule. Editing uses the console's shared Monaco `CodeEditor`
 * (never a bundled editor); ⌘S in an editor saves that rule. Dirty
 * editors report into the page-level guard so navigating away asks first.
 */

/** Writes a rule edited from `expected`; resolves to what the rule holds
 * after the write, or null when it did not land. */
type SetRule = (
  name: string,
  content: string,
  expected: string,
) => Promise<string | null>

interface RulesPanelProps {
  rules: MemoryRule[]
  onSet: SetRule
  busy: boolean
  reportDirty: (delta: number) => void
}

function RuleEditor({
  name,
  initial,
  onSet,
  busy,
  reportDirty,
  autofocus,
}: {
  name: string
  initial: string
  onSet: SetRule
  busy: boolean
  reportDirty: (delta: number) => void
  /** This is the rules panel's default focus target — see its own comment. */
  autofocus?: boolean
}) {
  const editorRef = useRef<CodeEditorHandle>(null)
  const [content, setContent] = useState(initial)
  // Re-seed the editor when a live refresh changes the rule on disk and
  // the user has no local edits in flight. After a successful save,
  // `touched` stays set until the refreshed `initial` catches up with the
  // saved content — clearing it earlier would flash the stale text back.
  const [touched, setTouched] = useState(false)
  const [confirmDelete, setConfirmDelete] = useState(false)
  // What the draft was edited from: sent as `expected`, so the worker
  // refuses (and the save merges) when the rule changed on disk meanwhile.
  const base = useRef(initial)
  // The draft as last rendered, for save() to read once its write is back.
  const latest = useRef(content)
  latest.current = content
  useEffect(() => {
    if (!touched) {
      setContent(initial)
      base.current = initial
    } else if (content === initial) setTouched(false)
  }, [initial, touched, content])

  const dirty = content !== initial
  useDirtyDelta(dirty, reportDirty)

  const save = async () => {
    if (!dirty || busy) return
    // Emptied content means delete — that path gets the explicit
    // confirm, never a silent removal via save.
    if (content.trim() === '') {
      setConfirmDelete(true)
      return
    }
    const sent = content
    const saved = await onSet(name, sent, base.current)
    if (saved === null) return
    base.current = baseAfterSave(sent, latest.current, saved)
    // The editor stays editable while saving: keep what was typed meanwhile.
    setContent((now) => (now === sent ? saved : now))
  }

  return (
    <Panel>
      <PanelHeader>
        <span className="mem-ui-rule-name">{name}.md</span>
        <div className="mem-ui-rule-actions">
          {dirty ? (
            <>
              <Badge variant="warn">Unsaved</Badge>
              <Button
                variant="ghost"
                size="sm"
                disabled={busy}
                onClick={() => void save()}
              >
                save
              </Button>
            </>
          ) : null}
          {confirmDelete ? (
            <>
              <Button
                risky="Deletes this rule and its text"
                variant="ghost"
                size="sm"
                disabled={busy}
                className="mem-ui-danger"
                onClick={() => {
                  // From `base`, not `initial`: a live refresh may hold lines
                  // the user never saw. Refused, the editor re-seeds from
                  // disk to show what changed.
                  void onSet(name, '', base.current).then((saved) => {
                    if (saved === null) setTouched(false)
                  })
                  setConfirmDelete(false)
                }}
              >
                delete {name}.md?
              </Button>
              <Button
                variant="ghost"
                size="sm"
                onClick={() => setConfirmDelete(false)}
              >
                keep
              </Button>
            </>
          ) : (
            <Button
              risky={false}
              variant="ghost"
              size="icon"
              disabled={busy}
              aria-label={`delete rule ${name}`}
              onClick={() => setConfirmDelete(true)}
            >
              <X size={16} aria-hidden />
            </Button>
          )}
        </div>
      </PanelHeader>
      <div
        className="mem-ui-rule-editor"
        // Forwards a page-level `.focus()` (⌘K, a go-to chord, or
        // `host.panels.open`) into Monaco — data-autofocus can only target a
        // DOM node, not the editor's own imperative handle.
        {...(autofocus
          ? {
              'data-autofocus': '',
              tabIndex: -1,
              onFocus: (event: React.FocusEvent<HTMLDivElement>) => {
                if (event.target === event.currentTarget)
                  editorRef.current?.focus()
              },
            }
          : {})}
      >
        <CodeEditor
          ref={editorRef}
          value={content}
          onChange={(next) => {
            setContent(next)
            setTouched(true)
          }}
          language="markdown"
          aria-label={`rule ${name}`}
          className="mem-ui-editor"
          placeholder="empty the content and save to remove this rule (asks to confirm)"
          onKeyDown={(e) => {
            // Observes keys bubbling out of Monaco — editing keys never
            // reach here; ⌘S saves this rule in place.
            if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') {
              e.preventDefault()
              void save()
            }
          }}
        />
      </div>
    </Panel>
  )
}

/** A rule name from whatever was typed or pasted: lowercased, separators
 * dashed, invalid chars dropped, trimmed to the 64-char limit. */
function slugifyRuleName(raw: string): string {
  return raw
    .toLowerCase()
    .replace(/[\s:/\\]+/g, '-')
    .replace(/[^a-z0-9_-]/g, '')
    .replace(/-{2,}/g, '-')
    .replace(/^[-_]+/, '')
    .slice(0, 64)
    .replace(/[-_]+$/, '')
}

export function RulesPanel({
  rules,
  onSet,
  busy,
  reportDirty,
}: RulesPanelProps) {
  const [newName, setNewName] = useState('')
  const validName = /^[a-z0-9][a-z0-9_-]{0,63}$/.test(newName)
  const suggestion = validName ? '' : slugifyRuleName(newName)

  return (
    <div className="mem-ui-stack">
      <p className="mem-ui-hint">
        every chat on this bank starts with these — word for word, every turn.
        put what must always hold here: voice, conventions, constants. correct
        the agent in chat ("stop using em-dashes") and the correction lands in
        learned.md by itself; each rule is a plain markdown file on disk, and
        editing it here or in your editor is the same thing.
      </p>
      {rules.length === 0 ? (
        <EmptyState
          title="no rules yet"
          description="add one named 'style' with a line like 'answer tersely, code first' — then ask anything in chat on this bank and watch every reply follow it. corrections you make in chat will grow a learned.md here on their own."
        />
      ) : (
        rules.map((rule, index) => (
          <RuleEditor
            key={rule.name}
            name={rule.name}
            initial={rule.content}
            onSet={onSet}
            busy={busy}
            reportDirty={reportDirty}
            autofocus={index === 0}
          />
        ))
      )}
      <form
        className="mem-ui-stack tight"
        onSubmit={(e) => {
          e.preventDefault()
          if (busy) return
          const name = validName ? newName : suggestion
          if (!name) return
          // '' = must not exist yet: an existing rule of that name is
          // refused instead of overwritten.
          void onSet(name, `# ${name}\n`, '').then((saved) => {
            if (saved !== null) setNewName('')
          })
        }}
      >
        <div className="mem-ui-row">
          <Input
            value={newName}
            onChange={setNewName}
            placeholder="name the rule first (e.g. style) — content goes in the editor after"
            aria-label="new rule name"
            className="mem-ui-flex1"
          />
          <Button
            type="submit"
            variant="ghost"
            size="sm"
            disabled={busy || (!validName && !suggestion)}
          >
            <Plus size={16} aria-hidden />
            add rule
          </Button>
        </div>
        {newName && !validName ? (
          <p className="mem-ui-subhint">
            {suggestion
              ? `names are lowercase-with-dashes (it becomes ${suggestion}.md) — adding will create "${suggestion}"; paste the content into its editor after`
              : 'names are lowercase letters, numbers, and dashes — like style or coding-rules'}
          </p>
        ) : null}
      </form>
    </div>
  )
}
