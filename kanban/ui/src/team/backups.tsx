import { Button, type ExtensionIii, SettingsList, SettingsRow, SettingsSection, useConfirm } from '@iii-dev/console-ui'
import { formatRelative } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useState } from 'react'
import { announcePlanChange, api, type Backup, plainError } from '../shared'

const size = (bytes: number) =>
  bytes < 1024 * 1024 ? `${Math.ceil(bytes / 1024)} KB` : `${(bytes / 1048576).toFixed(1)} MB`

/** The copies of this machine's board: made each day and before anything that rewrites many tickets. */
export function BackupsSection({ iii }: { iii: ExtensionIii }) {
  const [list, setList] = useState<{ backups: Backup[]; folder: string; keep_days: number } | null>(null)
  const [said, setSaid] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [all, setAll] = useState(false)
  const { confirm, dialog } = useConfirm()
  const read = useCallback(async () => {
    try {
      setList(await api.backups(iii))
    } catch (caught) {
      setSaid(plainError(caught))
    }
  }, [iii])
  useEffect(() => {
    void read()
  }, [read])
  const run = async (work: () => Promise<string>) => {
    if (busy) return
    setBusy(true)
    setSaid(null)
    try {
      setSaid(await work())
    } catch (caught) {
      setSaid(plainError(caught))
    } finally {
      setBusy(false)
      void read()
    }
  }
  const restore = async (backup: Backup) => {
    const yes = await confirm({
      title: `Go back to ${new Date(backup.at).toLocaleString()}?`,
      description:
        'Every ticket, comment and project of this machine’s board becomes what it was then. The board as it is now is copied first, so you can come back.',
      confirmLabel: 'Restore this copy',
      tone: 'danger',
    })
    if (!yes) return
    await run(async () => {
      const done = await api.restoreBackup(iii, backup.name)
      announcePlanChange()
      return `The board has ${done.tickets} tickets again.`
    })
  }
  const backups = list?.backups ?? []
  const shown = all ? backups : backups.slice(0, 3)
  return (
    <SettingsSection
      action={
        <Button
          disabled={busy}
          onClick={() =>
            void run(async () => {
              await api.backUp(iii)
              return 'Copied.'
            })
          }
          size="sm"
          variant="pill"
        >
          Back up now
        </Button>
      }
      description={
        list
          ? list.keep_days > 0
            ? `Of the board of this machine. One each day, kept ${list.keep_days} days in ${list.folder}.`
            : `Of the board of this machine, in ${list.folder}. The daily copy is off.`
          : undefined
      }
      title="Backups"
    >
      <SettingsList>
        {said ? <SettingsRow description={said} label="Last action" layout="stacked" role="status" /> : null}
        {list && backups.length === 0 ? (
          <SettingsRow description="The first is made with the next change." label="No copies yet" />
        ) : null}
        {shown.map((backup) => (
          <SettingsRow
            action={
              <Button disabled={busy} onClick={() => void restore(backup)} size="sm" variant="ghost">
                Restore…
              </Button>
            }
            description={`${backup.daily ? 'Daily' : 'Kept until you delete it'} · ${size(backup.bytes)}`}
            key={backup.name}
            label={`${new Date(backup.at).toLocaleString()} (${formatRelative(backup.at)})`}
          />
        ))}
        {backups.length > shown.length ? (
          <SettingsRow
            action={
              <Button onClick={() => setAll(true)} size="sm" variant="ghost">
                Show all
              </Button>
            }
            label={`${backups.length - shown.length} more`}
          />
        ) : null}
      </SettingsList>
      {dialog}
    </SettingsSection>
  )
}
