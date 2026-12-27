import { Button } from '@/components/shadcn/button'
import { type Path, pathGet, pathToPointer } from '../../lib/schema/path'
import { isSecretSetting } from '../../lib/schema/secret'
import type { JsonSchema, JsonValue } from './api'

interface ConflictNoticeProps {
  conflicts: readonly Path[]
  draft: JsonValue
  stored: JsonValue
  schema: JsonSchema | null
  disabled: boolean
  onKeepMine: (path: Path) => void
  onTakeStored: (path: Path) => void
}

/**
 * The settings somebody else changed while the form was open and the
 * operator changed too: both values, and a button for each. Saving waits
 * until every one is decided.
 */
export function ConflictNotice({
  conflicts,
  draft,
  stored,
  schema,
  disabled,
  onKeepMine,
  onTakeStored,
}: ConflictNoticeProps) {
  if (conflicts.length === 0) return null
  return (
    <section
      aria-label="Settings changed elsewhere"
      className="max-h-64 overflow-y-auto overscroll-contain py-1"
    >
      <p role="alert" className="text-sm leading-5 text-foreground">
        {conflicts.length === 1
          ? 'This setting was changed somewhere else while you were editing. Choose the value to keep.'
          : 'These settings were changed somewhere else while you were editing. Choose the values to keep.'}
      </p>
      <ul className="mt-1 divide-y divide-border">
        {conflicts.map((path) => {
          const name = path.length === 0 ? 'All settings' : path.join('.')
          const secret = isSecretSetting(schema, path)
          return (
            <li key={pathToPointer(path)} className="py-2">
              <p className="text-sm leading-5 font-medium break-words text-foreground">
                {name}
              </p>
              <Choice
                label="Yours"
                value={pathGet(draft, path)}
                secret={secret}
                action="Keep yours"
                actionLabel={`Keep your value for ${name}`}
                disabled={disabled}
                onChoose={() => onKeepMine(path)}
              />
              <Choice
                label="Saved"
                value={pathGet(stored, path)}
                secret={secret}
                action="Use saved"
                actionLabel={`Use the saved value for ${name}`}
                disabled={disabled}
                onChoose={() => onTakeStored(path)}
              />
            </li>
          )
        })}
      </ul>
    </section>
  )
}

function Choice({
  label,
  value,
  secret,
  action,
  actionLabel,
  disabled,
  onChoose,
}: {
  label: string
  value: JsonValue | undefined
  secret: boolean
  action: string
  actionLabel: string
  disabled: boolean
  onChoose: () => void
}) {
  return (
    <div className="mt-1 flex items-center gap-3">
      <span className="w-12 shrink-0 text-sm leading-5 text-muted-foreground">
        {label}
      </span>
      <span className="line-clamp-3 min-w-0 flex-1 text-sm leading-5 break-words text-foreground">
        {describe(value, secret)}
      </span>
      <Button
        type="button"
        variant="secondary"
        size="sm"
        aria-label={actionLabel}
        disabled={disabled}
        onClick={onChoose}
      >
        {action}
      </Button>
    </div>
  )
}

function describe(value: JsonValue | undefined, secret: boolean): string {
  if (value === undefined || value === null) return 'Not set'
  if (value === '') return 'Empty'
  if (secret) return 'Hidden'
  return typeof value === 'string' ? value : JSON.stringify(value)
}
