import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  type Host,
  List,
  ListItem,
  Skeleton,
  StatusPanel,
  useConfirm,
} from '@iii-dev/console-ui'
import { errorMessage, formatBytes } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useRef, useState } from 'react'
import { DEFAULT_TENANT, DeviceApi, deviceKey, type Storage, type WorkerId } from '../lib/api'

type Row = Storage['devices'][number] & { api: DeviceApi }

interface Found {
  rows: Row[]
  free?: number
  problems: string[]
}

/** Stands for all devices that are gone; no udid is empty. */
const DELETED = ''

/** Largest first: that is what somebody short of room looks for. */
async function readStorage(host: Host, workers: readonly WorkerId[], tenant: string): Promise<Found> {
  const apis = workers
    .filter((worker) => worker === 'ios-simulator' || tenant === DEFAULT_TENANT)
    .map((worker) => new DeviceApi(host.iii, worker, tenant))
  const answers = await Promise.allSettled(apis.map((api) => api.storage()))
  const found: Found = { rows: [], problems: [] }
  answers.forEach((answer, i) => {
    if (answer.status === 'rejected') {
      found.problems.push(errorMessage(answer.reason))
      return
    }
    const { devices, left_over } = answer.value
    found.rows.push(...devices.map((device) => ({ ...device, api: apis[i] })))
    // Pictures outlive a device that was deleted in Xcode or Android Studio.
    if (left_over.count > 0) {
      found.rows.push({
        udid: DELETED,
        name: 'Deleted devices',
        bytes: 0,
        media_bytes: left_over.bytes,
        ours: false,
        api: apis[i],
      })
    }
    found.free ??= answer.value.free_bytes
  })
  found.rows.sort((a, b) => b.bytes + b.media_bytes - (a.bytes + a.media_bytes))
  return found
}

/**
 * What each device and its pictures take, and what of it can go. Only devices
 * the worker made can be deleted here: Xcode's and Android Studio's are theirs.
 */
export function StorageDialog({
  host,
  workers,
  tenant,
  open,
  onOpenChange,
}: {
  host: Host
  workers: readonly WorkerId[]
  tenant: string
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const [found, setFound] = useState<Found | null>(null)
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const { confirm, dialog } = useConfirm()
  const question = useRef(0)
  const asked = workers.join(' ')

  const read = useCallback(async () => {
    const mine = ++question.current
    const next = await readStorage(host, asked.split(' ').filter(Boolean) as WorkerId[], tenant)
    if (mine === question.current) setFound(next)
  }, [host, asked, tenant])
  const latest = useRef(read)
  latest.current = read

  useEffect(() => {
    if (!open) return
    setFound(null)
    setProblem(null)
    void read()
    return () => {
      question.current++
    }
  }, [open, read])

  const remove = async (title: string, description: string, run: () => Promise<unknown>) => {
    if (!(await confirm({ title, description, tone: 'danger', confirmLabel: 'Delete' }))) return
    setBusy(true)
    setProblem(null)
    try {
      await run()
    } catch (err) {
      setProblem(errorMessage(err))
    }
    // The dialog may show another tenant by now.
    await latest.current()
    setBusy(false)
  }

  const removeMedia = (row: Row) =>
    remove(
      `Delete the pictures of ${row.name}?`,
      `Its screenshots and recordings, ${formatBytes(row.media_bytes)}, are removed for good.${row.udid === DELETED ? '' : ' The device stays.'}`,
      async () => {
        if (row.udid === DELETED) return row.api.deleteLeftOver()
        for (const item of await row.api.media(row.udid)) await row.api.deleteMedia(item.name)
      },
    )
  const removeDevice = (row: Row) =>
    remove(
      `Delete ${row.name}?`,
      `The device, its apps and data, and its pictures, ${formatBytes(row.bytes + row.media_bytes)}, are removed for good.`,
      () => row.api.remove(row.udid),
    )

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="ios-ui-storage">
        <DialogTitle>What the devices take</DialogTitle>
        <DialogDescription>
          {found?.free === undefined
            ? 'On the disk, largest first.'
            : `${formatBytes(found.free)} are free on the disk.`}
        </DialogDescription>
        {[...(found?.problems ?? []), ...(problem ? [problem] : [])].map((text) => (
          <StatusPanel key={text} variant="alert" role="alert" headline={text} />
        ))}
        {found ? (
          <div className="ios-ui-storage-list">
            <List>
              {found.rows.map((row) => (
                <ListItem
                  key={deviceKey(row.api.worker, tenant, row.udid)}
                  as="div"
                  label={row.name}
                  description={
                    row.udid === DELETED
                      ? `pictures ${formatBytes(row.media_bytes)}`
                      : row.media_bytes > 0
                        ? `${formatBytes(row.bytes)} · pictures ${formatBytes(row.media_bytes)}`
                        : formatBytes(row.bytes)
                  }
                  trailing={
                    <span className="ios-ui-control-actions">
                      {row.media_bytes > 0 ? (
                        <Button variant="ghost" size="sm" disabled={busy} onClick={() => void removeMedia(row)}>
                          Delete pictures
                        </Button>
                      ) : null}
                      {row.ours ? (
                        <Button variant="ghost" size="sm" disabled={busy} onClick={() => void removeDevice(row)}>
                          Delete
                        </Button>
                      ) : null}
                    </span>
                  }
                />
              ))}
            </List>
          </div>
        ) : (
          <div className="ios-ui-skeletons" aria-busy="true">
            <Skeleton className="ios-ui-skeleton-row" />
            <Skeleton className="ios-ui-skeleton-row" />
          </div>
        )}
        {dialog}
      </DialogContent>
    </Dialog>
  )
}
