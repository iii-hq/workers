import {
  type ReactNode,
  type RefObject,
  useEffect,
  useId,
  useRef,
  useState,
} from 'react'
import { Button } from '@/components/shadcn/button'
import { Checkbox } from '@/components/shadcn/checkbox'
import { Dialog } from '@/components/shadcn/dialog'
import { Input } from '@/components/shadcn/input'
import { Pressable } from '@/components/ui/Pressable'
import {
  addAccount,
  type ClaudeAccount,
  parseAccountsError,
  removeAccount,
  updateAccount,
} from '@/lib/backend/claude-accounts'
import {
  ACCOUNT_COLORS,
  ADD_EXPLAIN,
  ADD_TITLE,
  COLOR_LABEL,
  CONTINUE_TO_SIGN_IN,
  colorName,
  colorTitle,
  DELETE_FOLDER,
  MAX_NAME,
  NAME_LABEL,
  NAME_PLACEHOLDER,
  nameProblem,
  nextColor,
  RENAME_BUTTON,
  RENAME_TITLE,
  removeButton,
  removeDescription,
  removeTitle,
} from '@/lib/claude-accounts-words'
import { cn } from '@/lib/utils'
import { AccountDot } from './AccountCard'
import {
  ChatSheetActions,
  ChatSheetBody,
  ChatSheetContent,
  ChatSheetHeader,
  SheetError,
  useActionSize,
} from './ChatSheet'

/** The five colours as swatches, the chosen one ringed (ColorChoice). */
function ColorChoice({
  value,
  onChange,
  labelledBy,
}: {
  value: string
  onChange: (token: string) => void
  labelledBy: string
}) {
  return (
    <div
      role="radiogroup"
      aria-labelledby={labelledBy}
      className="-ml-2 flex items-center gap-1"
    >
      {ACCOUNT_COLORS.map((token) => {
        const selected = token === value
        return (
          <Pressable
            key={token}
            role="radio"
            aria-checked={selected}
            aria-label={colorName(token)}
            data-account-swatch={token}
            onClick={() => onChange(token)}
            className="flex size-control-lg items-center justify-center rounded-md hover:bg-surface-hover pointer-coarse:size-control-touch"
          >
            <AccountDot
              color={token}
              className={cn(
                'size-5',
                selected && 'outline-2 outline-offset-3 outline-ink',
              )}
            />
          </Pressable>
        )
      })}
    </div>
  )
}

function Shell({
  open,
  onOpenChange,
  title,
  description,
  children,
  actions,
  initialFocus,
  name,
  centred = false,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  title: string
  description?: string
  children: ReactNode
  actions: ReactNode
  initialFocus?: RefObject<HTMLInputElement | null>
  name: string
  centred?: boolean
}) {
  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <ChatSheetContent
        data-account-dialog={name}
        width="sm"
        centred={centred}
        initialFocus={initialFocus}
      >
        <ChatSheetHeader title={title} subtitle={description} />
        <ChatSheetBody>{children}</ChatSheetBody>
        <ChatSheetActions>{actions}</ChatSheetActions>
      </ChatSheetContent>
    </Dialog>
  )
}

/** The account's name, with what is wrong with it under the field. */
function NameField({
  ref,
  id,
  value,
  problem,
  placeholder,
  onChange,
}: {
  ref: RefObject<HTMLInputElement | null>
  id: string
  value: string
  problem: string | null
  placeholder?: string
  onChange: (name: string) => void
}) {
  return (
    <div className="flex flex-col gap-1.5">
      <label htmlFor={id} className="text-body font-medium text-ink">
        {NAME_LABEL}
      </label>
      <Input
        ref={ref}
        id={id}
        name="account-name"
        value={value}
        className="h-control-touch"
        maxLength={MAX_NAME + 8}
        autoComplete="off"
        spellCheck={false}
        placeholder={placeholder}
        aria-invalid={problem ? true : undefined}
        onChange={(e) => onChange(e.currentTarget.value)}
      />
      {problem ? (
        <p role="alert" className="text-body text-alert">
          {problem}
        </p>
      ) : null}
    </div>
  )
}

/**
 * "Add a Claude Code account": the name and the colour, then the sign-in
 * (`onAdded` opens it). The worker's id is the name's slug.
 */
export function AddAccountDialog({
  open,
  onOpenChange,
  accounts,
  onAdded,
}: {
  open: boolean
  onOpenChange: (open: boolean) => void
  accounts: readonly ClaudeAccount[]
  onAdded: (account: ClaudeAccount) => void
}) {
  const [name, setName] = useState('')
  const [color, setColor] = useState<string>('blue')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const ref = useRef<HTMLInputElement>(null)
  const ids = useId()
  const actionSize = useActionSize()
  // biome-ignore lint/correctness/useExhaustiveDependencies: seeded once per open
  useEffect(() => {
    if (!open) return
    setName('')
    setColor(nextColor(accounts))
    setError(null)
    setBusy(false)
  }, [open])
  const problem = nameProblem(name, accounts)
  const submit = async () => {
    const trimmed = name.trim()
    if (busy || !trimmed || problem) return
    setBusy(true)
    setError(null)
    try {
      const account = await addAccount({ name: trimmed, color })
      onOpenChange(false)
      onAdded(account)
    } catch (err) {
      setError(parseAccountsError(err).message)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Shell
      open={open}
      onOpenChange={onOpenChange}
      title={ADD_TITLE}
      initialFocus={ref}
      name="add"
      actions={
        <>
          <Button
            size={actionSize}
            variant="secondary"
            onClick={() => onOpenChange(false)}
          >
            Cancel
          </Button>
          <Button
            size={actionSize}
            type="submit"
            form={`${ids}-form`}
            disabled={busy || !name.trim() || Boolean(problem)}
          >
            {CONTINUE_TO_SIGN_IN}
          </Button>
        </>
      }
    >
      <form
        id={`${ids}-form`}
        noValidate
        className="flex flex-col gap-4"
        onSubmit={(e) => {
          e.preventDefault()
          void submit()
        }}
      >
        <NameField
          ref={ref}
          id={`${ids}-name`}
          value={name}
          problem={problem}
          placeholder={NAME_PLACEHOLDER}
          onChange={setName}
        />
        <div className="flex flex-col gap-2">
          <span id={`${ids}-color`} className="text-body font-medium text-ink">
            {COLOR_LABEL}
          </span>
          <ColorChoice
            value={color}
            onChange={setColor}
            labelledBy={`${ids}-color`}
          />
        </div>
        <p className="text-body text-ink-faint">{ADD_EXPLAIN}</p>
        {error ? <SheetError>{error}</SheetError> : null}
      </form>
    </Shell>
  )
}

/** "Rename account". */
export function RenameAccountDialog({
  account,
  accounts,
  onClose,
}: {
  account: ClaudeAccount | null
  accounts: readonly ClaudeAccount[]
  onClose: () => void
}) {
  const [name, setName] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const ref = useRef<HTMLInputElement>(null)
  const ids = useId()
  const actionSize = useActionSize()
  useEffect(() => {
    if (!account) return
    setName(account.name)
    setError(null)
    setBusy(false)
  }, [account])
  if (!account) return null
  const problem = nameProblem(name, accounts, account.id)
  const submit = async () => {
    const trimmed = name.trim()
    if (busy || !trimmed || problem) return
    if (trimmed === account.name) {
      onClose()
      return
    }
    setBusy(true)
    try {
      await updateAccount({ account: account.id, name: trimmed })
      onClose()
    } catch (err) {
      setError(parseAccountsError(err).message)
    } finally {
      setBusy(false)
    }
  }
  return (
    <Shell
      open
      onOpenChange={(open) => !open && onClose()}
      title={RENAME_TITLE}
      initialFocus={ref}
      name="rename"
      actions={
        <>
          <Button size={actionSize} variant="secondary" onClick={onClose}>
            Cancel
          </Button>
          <Button
            size={actionSize}
            type="submit"
            form={`${ids}-form`}
            disabled={busy || !name.trim() || Boolean(problem)}
          >
            {RENAME_BUTTON}
          </Button>
        </>
      }
    >
      <form
        id={`${ids}-form`}
        noValidate
        onSubmit={(e) => {
          e.preventDefault()
          void submit()
        }}
      >
        <NameField
          ref={ref}
          id={`${ids}-name`}
          value={name}
          problem={problem ?? error}
          onChange={setName}
        />
      </form>
    </Shell>
  )
}

/** "Color of Personal": a click on a swatch saves it. */
export function AccountColorDialog({
  account,
  onClose,
}: {
  account: ClaudeAccount | null
  onClose: () => void
}) {
  const [error, setError] = useState<string | null>(null)
  const ids = useId()
  const actionSize = useActionSize()
  useEffect(() => {
    if (account) setError(null)
  }, [account])
  if (!account) return null
  return (
    <Shell
      open
      onOpenChange={(open) => !open && onClose()}
      title={colorTitle(account.name)}
      name="color"
      actions={
        <Button size={actionSize} variant="secondary" onClick={onClose}>
          Cancel
        </Button>
      }
    >
      <span id={`${ids}-color`} className="sr-only">
        {COLOR_LABEL}
      </span>
      <ColorChoice
        value={account.color}
        labelledBy={`${ids}-color`}
        onChange={(token) => {
          if (token === account.color) {
            onClose()
            return
          }
          updateAccount({ account: account.id, color: token })
            .then(onClose)
            .catch((err: unknown) => setError(parseAccountsError(err).message))
        }}
      />
      {error ? <SheetError>{error}</SheetError> : null}
    </Shell>
  )
}

/** "Remove Personal?", with "Also delete its folder". */
export function RemoveAccountDialog({
  account,
  onClose,
}: {
  account: ClaudeAccount | null
  onClose: () => void
}) {
  const [deleteFiles, setDeleteFiles] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const ids = useId()
  const actionSize = useActionSize()
  useEffect(() => {
    if (!account) return
    setDeleteFiles(false)
    setError(null)
    setBusy(false)
  }, [account])
  if (!account) return null
  return (
    <Shell
      open
      onOpenChange={(open) => !open && !busy && onClose()}
      title={removeTitle(account.name)}
      description={deleteFiles ? undefined : removeDescription(false)}
      name="remove"
      centred
      actions={
        <>
          <Button
            size={actionSize}
            variant="secondary"
            disabled={busy}
            onClick={onClose}
          >
            Cancel
          </Button>
          <Button
            size={actionSize}
            variant="destructive"
            disabled={busy}
            onClick={() => {
              setBusy(true)
              setError(null)
              removeAccount(account.id, deleteFiles)
                .then(onClose)
                .catch((err: unknown) =>
                  setError(parseAccountsError(err).message),
                )
                .finally(() => setBusy(false))
            }}
          >
            {removeButton(deleteFiles)}
          </Button>
        </>
      }
    >
      <label
        htmlFor={`${ids}-delete`}
        className="flex min-h-control-touch cursor-pointer items-start gap-3 border-y border-edge py-3 text-sm text-ink"
      >
        <Checkbox
          id={`${ids}-delete`}
          checked={deleteFiles}
          className="mt-0.5"
          onCheckedChange={(checked) => setDeleteFiles(checked === true)}
        />
        <span className="flex min-w-0 flex-col gap-1">
          <span>{DELETE_FOLDER}</span>
          {account.dirDisplay ? (
            <span className="font-mono text-xs break-all text-ink-faint">
              {account.dirDisplay}
            </span>
          ) : null}
          {deleteFiles ? (
            <span role="status" className="text-body text-alert">
              {removeDescription(true)}
            </span>
          ) : null}
        </span>
      </label>
      {error ? <SheetError>{error}</SheetError> : null}
    </Shell>
  )
}
