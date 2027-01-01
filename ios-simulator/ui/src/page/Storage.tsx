import {
  Button,
  Dialog,
  DialogContent,
  DialogDescription,
  DialogTitle,
  List,
  ListItem,
  Skeleton,
  StatusPanel,
  useConfirm,
} from '@iii-dev/console-ui'
import { errorMessage, formatBytes } from '@iii-dev/console-ui/format'
import { useCallback, useEffect, useRef, useState } from 'react'
import type { SimApi, Storage } from '../lib/api'

type Row = Storage['devices'][number]

interface Found {
  rows: Row[]
  free?: number
  problem?: string
}

/** Stands for all simulators that are gone; no udid is empty. */
const DELETED = ''
/** Folders and rounding aren't worth one. */
const WORTH_A_ROW = 1024 * 1024

/** Largest first: that is what somebody short of room looks for. */
async function readStorage(api: SimApi): Promise<Found> {
  try {
    const { devices, media_bytes, free_bytes } = await api.storage()
    const rows: Row[] = [...devices]
    // Pictures outlive a simulator that was deleted in Xcode.
    const left = media_bytes - devices.reduce((sum, device) => sum + device.media_bytes, 0)
    if (left > WORTH_A_ROW) {
      rows.push({ udid: DELETED, name: 'Deleted simulators', bytes: 0, media_bytes: left, ours: false })
    }
    rows.sort((a, b) => b.bytes + b.media_bytes - (a.bytes + a.media_bytes))
    return { rows, free: free_bytes }
  } catch (err) {
    return { rows: [], problem: errorMessage(err) }
  }
}

/**
 * What each simulator and its pictures take, and what of it can go. Only those
 * the worker made can be deleted here: Xcode's are Xcode's.
 */
export function StorageDialog({
  api,
  open,
  onOpenChange,
}: {
  api: SimApi
  open: boolean
  onOpenChange: (open: boolean) => void
}) {
  const [found, setFound] = useState<Found | null>(null)
  const [busy, setBusy] = useState(false)
  const [problem, setProblem] = useState<string | null>(null)
  const { confirm, dialog } = useConfirm()
  const question = useRef(0)

  const read = useCallback(async () => {
    const mine = ++question.current
    const next = await readStorage(api)
    if (mine === question.current) setFound(next)
  }, [api])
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
      `Its screenshots and recordings, ${formatBytes(row.media_bytes)}, are removed for good.${row.udid === DELETED ? '' : ' The simulator stays.'}`,
      async () => {
        const all = row.udid === DELETED
        const items = await api.media(all ? undefined : row.udid)
        // Read after the pictures: a simulator made meanwhile keeps its own.
        const there = new Set(all ? (await api.devices()).map((device) => device.udid) : [])
        for (const item of items) {
          if (!there.has(item.udid)) await api.deleteMedia(item.name)
        }
      },
    )
  const removeDevice = (row: Row) =>
    remove(
      `Delete ${row.name}?`,
      `The simulator, its apps and data, and its pictures, ${formatBytes(row.bytes + row.media_bytes)}, are removed for good.`,
      () => api.remove(row.udid),
    )

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent className="ios-ui-storage">
        <DialogTitle>What the simulators take</DialogTitle>
        <DialogDescription>
          {found?.free === undefined
            ? 'On the disk, largest first.'
            : `${formatBytes(found.free)} are free on the disk.`}
        </DialogDescription>
        {[found?.problem, problem].map((text) =>
          text ? <StatusPanel key={text} variant="alert" role="alert" headline={text} /> : null,
        )}
        {found ? (
          <div className="ios-ui-storage-list">
            <List>
              {found.rows.map((row) => (
                <ListItem
                  key={row.udid}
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
