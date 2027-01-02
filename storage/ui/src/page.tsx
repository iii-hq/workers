import {
  Breadcrumb,
  Button,
  EmptyState,
  Eyebrow,
  type Host,
  IconButton,
  List,
  ListItem,
  PageBody,
  type PageCommandsApi,
  PageHeader,
  PageMain,
  type PageRenderProps,
  PageShell,
  PageSidebar,
  type PanelContextEvent,
  Skeleton,
  StatusBar,
  StatusDot,
  StatusPanel,
  Toolbar,
  useConfirm,
} from '@iii-dev/console-ui'
import { copyText, formatBytes } from '@iii-dev/console-ui/format'
import { useContainerNarrow } from '@iii-dev/console-ui/hooks'
import { ChevronLeft, ChevronRight, Database, Download, File, Folder, RefreshCw, Trash2, Upload } from '@iii-workers/icons'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { stageLabel } from './configuration/bucket'
import { BucketIcon } from './lib/bucket-icons'
import { bucketUnavailable, errorText, innerError } from './lib/errors'
import {
  attachmentDisposition,
  encodeBase64,
  INLINE_CAP,
  RELAY_UPLOAD_TOO_LARGE,
  readThroughWorker,
} from './lib/objects'
import { ObjectPreview } from './ObjectPreview'
import { parseStoragePanelContext } from './panel-context'
import { useBuckets, useFolder } from './useListings'
import { leafName, parentPrefix } from './widgets'

const NARROW_BELOW = 760
interface ObjectMetadata {
  content_type: string
  etag: string
  last_modified: string
  size: number
}

interface PersistedState {
  bucket?: string
  prefix?: string
  objectKey?: string
}

/** What a failed call says, with a bucket the worker could not build named as such. */
interface CallError {
  headline?: string
  detail: string
}

function describeError(error: unknown): CallError {
  const unavailable = bucketUnavailable(error)
  if (unavailable) {
    return {
      headline: 'Bucket unavailable',
      detail: [stageLabel(unavailable.stage), unavailable.message].filter(Boolean).join(' · '),
    }
  }
  return { detail: errorText(error) }
}

/** Hand a blob to the browser as a download named `filename`. */
function saveBlob(blob: Blob, filename: string) {
  const url = URL.createObjectURL(blob)
  const link = document.createElement('a')
  link.href = url
  link.download = filename
  link.rel = 'noopener'
  document.body.append(link)
  link.click()
  link.remove()
  setTimeout(() => URL.revokeObjectURL(url), 60_000)
}

function readPersisted(tabId: string): PersistedState {
  if (!tabId) return {}
  try {
    return JSON.parse(localStorage.getItem(`iii:storage-ui:${tabId}`) ?? '{}') as PersistedState
  } catch {
    return {}
  }
}

function StorageExplorer({
  host,
  panelSide,
  tabId,
  panelContext,
  commands,
  narrow,
}: {
  host: Host
  panelSide: 'left' | 'right'
  tabId: string
  panelContext?: PanelContextEvent
  commands?: PageCommandsApi
  narrow: boolean
}) {
  const persisted = useMemo(() => readPersisted(tabId), [tabId])
  const {
    data: buckets,
    current,
    error: bucketError,
    fresh: bucketsFresh,
    refresh: loadBuckets,
  } = useBuckets(host)
  const { confirm, dialog } = useConfirm()
  const [bucketName, setBucketName] = useState<string | null>(persisted.bucket ?? null)
  const [prefix, setPrefix] = useState(persisted.prefix ?? '')
  const [objectKey, setObjectKey] = useState<string | null>(persisted.objectKey ?? null)
  const [head, setHead] = useState<{ bucket: string; key: string; data: ObjectMetadata; revision: number } | null>(null)
  const [metadataRevision, setMetadataRevision] = useState(0)
  const metadata =
    head && head.bucket === bucketName && head.key === objectKey && head.revision === metadataRevision ? head.data : null
  const refreshMetadata = useCallback(() => {
    setHead(null)
    setMetadataRevision((revision) => revision + 1)
  }, [])
  const [metadataError, setMetadataError] = useState<CallError | null>(null)
  const [transfer, setTransfer] = useState<string | null>(null)
  const [actionError, setActionError] = useState<string | null>(null)
  const fileInputRef = useRef<HTMLInputElement | null>(null)
  const bucketRef = useRef(bucketName)
  const prefixRef = useRef(prefix)
  const objectRef = useRef(objectKey)
  bucketRef.current = bucketName
  prefixRef.current = prefix
  objectRef.current = objectKey

  const selectedRow = buckets?.find((bucket) => bucket.name === bucketName)
  const selectedBucket = bucketName ? current?.get(bucketName) : undefined
  // Listed but not built: its calls would only fail with BUCKET_UNAVAILABLE.
  const bucketBroken = Boolean(selectedBucket?.error)
  const {
    listing,
    error: listingError,
    refresh: loadListing,
    fresh: folderFresh,
    hasMore,
    canLoadMore,
    loadMore,
    loadingMore,
  } = useFolder(host, selectedRow && !bucketBroken ? bucketName : null, prefix)
  const refreshFolder = useCallback(() => {
    loadListing()
    refreshMetadata()
  }, [loadListing, refreshMetadata])
  const canUpload = Boolean(selectedBucket) && bucketsFresh && folderFresh && !bucketBroken && transfer === null
  const canAct = canUpload && metadata !== null
  const updating = (buckets && !bucketsFresh) || (listing && !folderFresh)

  useEffect(() => {
    if (bucketsFresh && bucketName && !selectedRow) {
      setBucketName(null)
      setPrefix('')
      setObjectKey(null)
    }
  }, [bucketsFresh, bucketName, selectedRow])

  useEffect(() => {
    if (!tabId) return
    try {
      localStorage.setItem(`iii:storage-ui:${tabId}`, JSON.stringify({ bucket: bucketName, prefix, objectKey }))
    } catch {
      // Per-tab persistence is best-effort.
    }
  }, [tabId, bucketName, prefix, objectKey])

  useEffect(() => {
    if (!bucketName || !objectKey || bucketBroken || !bucketsFresh || !selectedBucket) {
      setHead(null)
      setMetadataError(null)
      return
    }
    let active = true
    const currentBucket = bucketName
    const currentObject = objectKey
    setHead(null)
    setMetadataError(null)
    host.iii
      .call<ObjectMetadata>('storage::headObject', {
        bucket: currentBucket,
        key: currentObject,
      })
      .then((response) => {
        if (active) {
          setHead({ bucket: currentBucket, key: currentObject, data: response, revision: metadataRevision })
        }
      })
      .catch((error: unknown) => {
        if (active) {
          setMetadataError(describeError(error))
        }
      })
    return () => {
      active = false
    }
  }, [host, bucketName, objectKey, bucketBroken, bucketsFresh, selectedBucket, metadataRevision])

  // A context from the palette source (or another worker's "inspect this
  // object" affordance) selects a bucket/prefix/object once the bucket list
  // has loaded — the page can mount before the first fetch resolves.
  const appliedContextRef = useRef(0)
  useEffect(() => {
    if (!panelContext || panelContext.id === appliedContextRef.current) return
    const context = parseStoragePanelContext(panelContext.context)
    if (!context) {
      appliedContextRef.current = panelContext.id
      return
    }
    if (!bucketsFresh || buckets === null || bucketError) return
    if (!buckets.some((b) => b.name === context.bucket)) {
      appliedContextRef.current = panelContext.id
      return
    }
    appliedContextRef.current = panelContext.id
    setBucketName(context.bucket)
    setPrefix(context.prefix ?? '')
    setObjectKey(context.objectKey ?? null)
    setActionError(null)
  }, [panelContext, buckets, bucketError, bucketsFresh])

  const openBucket = (name: string) => {
    setBucketName(name)
    setPrefix('')
    setObjectKey(null)
    setActionError(null)
  }

  const openFolder = (nextPrefix: string) => {
    setPrefix(nextPrefix)
    setObjectKey(null)
    setActionError(null)
  }

  const goBack = () => {
    if (objectKey) {
      setObjectKey(null)
    } else if (prefix) {
      openFolder(parentPrefix(prefix))
    } else {
      setBucketName(null)
    }
  }

  const upload = async (file: File) => {
    if (!canUpload || !bucketName || !selectedBucket) return
    const key = `${prefix}${file.name}`
    const contentType = file.type || 'application/octet-stream'
    setTransfer(`uploading ${file.name}`)
    setActionError(null)
    try {
      let exists = listing?.objects.some((object) => object.key === key)
      if (!exists && hasMore) {
        try {
          await host.iii.call('storage::headObject', { bucket: bucketName, key })
          exists = true
        } catch (error) {
          if (innerError(error)?.code !== 'OBJECT_NOT_FOUND') throw error
        }
      }
      if (exists && !(await confirm({ title: `Replace ${file.name}?`, confirmLabel: 'Replace' }))) return
      if (bucketRef.current !== bucketName || prefixRef.current !== prefix) return
      if (selectedBucket.provider === 'local') {
        const signed = await host.iii.call<{
          url: string
          fields: Record<string, string>
        }>('storage::presignPost', {
          bucket: bucketName,
          key,
          content_type: contentType,
          expires_in_seconds: 600,
        })
        const body = new FormData()
        for (const [field, value] of Object.entries(signed.fields)) body.append(field, value)
        body.append('file', file)
        const response = await fetch(signed.url, { method: 'POST', body })
        if (!response.ok) throw new Error(`upload failed with HTTP ${response.status}`)
      } else if (selectedBucket.direct_downloads === false) {
        // No signed links for this bucket: small files go through the worker.
        if (file.size > INLINE_CAP) throw new Error(RELAY_UPLOAD_TOO_LARGE)
        await host.iii.call(
          'storage::putObject',
          {
            bucket: bucketName,
            key,
            content_type: contentType,
            body_base64: encodeBase64(new Uint8Array(await file.arrayBuffer())),
          },
          { timeoutMs: 120_000 },
        )
      } else {
        const signed = await host.iii.call<{ url: string }>('storage::presignUrl', {
          bucket: bucketName,
          key,
          method: 'PUT',
          content_type: contentType,
          expires_in_seconds: 600,
        })
        const response = await fetch(signed.url, {
          method: 'PUT',
          headers: { 'Content-Type': contentType },
          body: file,
        })
        if (!response.ok) throw new Error(`upload failed with HTTP ${response.status}`)
      }
      if (bucketRef.current === bucketName && prefixRef.current === prefix) {
        refreshFolder()
        setObjectKey(key)
      }
    } catch (error) {
      setActionError(describeError(error).detail)
    } finally {
      setTransfer(null)
      if (fileInputRef.current) fileInputRef.current.value = ''
    }
  }

  // A bucket that cannot sign links is read through the worker, in ranged
  // reads, and saved from memory; every other download is a signed link.
  const downloadThroughWorker = async (bucket: string, key: string) => {
    const name = leafName(key)
    setTransfer(`reading ${name}`)
    setActionError(null)
    try {
      const head =
        metadata && objectRef.current === key
          ? metadata
          : await host.iii.call<ObjectMetadata>('storage::headObject', {
              bucket,
              key,
            })
      const blob = await readThroughWorker(host, bucket, key, head.size, {
        contentType: head.content_type,
        onProgress: (done, total) => setTransfer(`reading ${name} · ${formatBytes(done)} of ${formatBytes(total)}`),
      })
      saveBlob(blob, name)
    } catch (error) {
      setActionError(describeError(error).detail)
    } finally {
      setTransfer(null)
    }
  }

  const download = async () => {
    if (!canAct || !bucketName || !objectKey) return
    if (selectedBucket?.direct_downloads === false) {
      await downloadThroughWorker(bucketName, objectKey)
      return
    }
    const popup = window.open('', '_blank')
    setTransfer(`preparing ${leafName(objectKey)}`)
    setActionError(null)
    try {
      const signed = await host.iii.call<{ url: string }>('storage::presignUrl', {
        bucket: bucketName,
        key: objectKey,
        method: 'GET',
        expires_in_seconds: 600,
        response_content_disposition: attachmentDisposition(leafName(objectKey)),
      })
      if (popup) popup.location.href = signed.url
      else window.location.assign(signed.url)
    } catch (error) {
      popup?.close()
      setActionError(describeError(error).detail)
    } finally {
      setTransfer(null)
    }
  }

  const remove = async () => {
    if (
      !canAct ||
      !bucketName ||
      !objectKey ||
      !(await confirm({
        title: `Delete ${leafName(objectKey)}?`,
        confirmLabel: 'Delete',
        tone: 'danger',
      }))
    )
      return
    const key = objectKey
    setTransfer(`deleting ${leafName(key)}`)
    setActionError(null)
    try {
      await host.iii.call('storage::deleteObject', {
        bucket: bucketName,
        key,
      })
      if (bucketRef.current === bucketName && objectRef.current === key) {
        setObjectKey(null)
        loadListing()
      }
    } catch (error) {
      setActionError(errorText(error))
    } finally {
      setTransfer(null)
    }
  }

  // The page's verbs, for the palette and for the keyboard while this pane
  // has the focus. The keys stay clear of the console's own.
  useEffect(
    () =>
      commands?.register([
        {
          id: 'upload',
          title: 'Upload a file',
          detail: 'Choose a file to upload into the current folder',
          keywords: ['file', 'add'],
          enabled: () => canUpload,
          run: () => {
            if (canUpload) fileInputRef.current?.click()
          },
        },
        {
          id: 'refresh',
          title: 'Refresh',
          detail: 'Reload buckets and the current folder',
          keywords: ['reload'],
          run: () => {
            loadBuckets()
            if (bucketName) refreshFolder()
          },
        },
      ]),
    [commands, bucketName, canUpload, loadBuckets, refreshFolder],
  )

  const showBuckets = !narrow || bucketName === null
  const showContents = !narrow || (bucketName !== null && objectKey === null)
  const showDetail = !narrow || objectKey !== null
  const rowCount = (listing?.common_prefixes.length ?? 0) + (listing?.objects.length ?? 0)

  return (
    <>
      {dialog}
      {updating ? <StatusBar role="status">{bucketError || listingError ? 'Not updated' : 'Updating…'}</StatusBar> : null}
      <PageBody side={panelSide}>
        {showBuckets ? (
          <PageSidebar
            label="buckets"
            side={panelSide}
            collapsible
            storageKey="storage:buckets"
            defaultWidth={204}
            narrow={narrow}
            data-autofocus=""
            tabIndex={-1}
            header={
              <div className="storage-ui-head">
                <Eyebrow>buckets</Eyebrow>
                <span className="storage-ui-spacer" />
                {buckets ? <span className="storage-ui-count">{buckets.length}</span> : null}
                <IconButton label="Refresh buckets" onClick={loadBuckets}>
                  <RefreshCw />
                </IconButton>
              </div>
            }
          >
            <div className="storage-ui-scroll">
              {bucketError ? (
                <StatusPanel
                  variant="alert"
                  headline="Could not load buckets"
                  detail={bucketError}
                  className="storage-ui-status"
                  action={
                    <Button variant="ghost" size="sm" onClick={loadBuckets}>
                      retry
                    </Button>
                  }
                />
              ) : null}
              {bucketError && !buckets ? null : buckets === null ? (
                <div className="storage-ui-skeleton" role="status" aria-label="Loading buckets">
                  <Skeleton />
                  <Skeleton />
                  <Skeleton />
                </div>
              ) : buckets.length === 0 ? (
                <EmptyState
                  compact
                  title="No buckets configured"
                  description="Add one in the storage worker configuration."
                  className="storage-ui-status"
                />
              ) : (
                <List className="storage-ui-list">
                  {buckets.map((bucket) => (
                    <ListItem
                      key={bucket.name}
                      selected={bucket.name === bucketName}
                      aria-current={bucket.name === bucketName ? 'true' : undefined}
                      leading={<BucketIcon name={bucket.display?.icon} color={bucket.display?.color} />}
                      label={bucket.name}
                      description={current?.get(bucket.name)?.error ? `${bucket.label} · unavailable` : bucket.label}
                      title={current?.get(bucket.name)?.error}
                      trailing={
                        current?.get(bucket.name)?.error ? (
                          <StatusDot tone="alert" aria-label="The worker could not build this bucket" />
                        ) : (
                          <ChevronRight className="iii-ui-icon" />
                        )
                      }
                      onClick={() => openBucket(bucket.name)}
                    />
                  ))}
                </List>
              )}
            </div>
          </PageSidebar>
        ) : null}

        {showContents ? (
          <section className={`storage-ui-contents${narrow ? ' narrow' : ''}`} aria-label="Bucket contents">
            {bucketName === null ? (
              <>
                <Toolbar as="header" aria-label="Objects">
                  <Eyebrow>objects</Eyebrow>
                </Toolbar>
                <EmptyState
                  compact
                  title="No bucket selected"
                  description="Select a bucket to browse its objects."
                  className="storage-ui-status"
                />
              </>
            ) : (
              <>
                <Toolbar
                  as="header"
                  aria-label="Folder"
                  end={
                    <>
                      {listing ? <span className="storage-ui-count">{rowCount}</span> : null}
                      <IconButton label="Refresh folder" onClick={refreshFolder}>
                        <RefreshCw />
                      </IconButton>
                      <Button
                        variant="primary"
                        size="sm"
                        disabled={!canUpload}
                        onClick={() => fileInputRef.current?.click()}
                      >
                        <Upload /> upload
                      </Button>
                    </>
                  }
                >
                  {narrow || prefix ? (
                    <IconButton label={prefix ? 'Go to parent folder' : 'Back to buckets'} onClick={goBack}>
                      <ChevronLeft />
                    </IconButton>
                  ) : null}
                  <Breadcrumb
                    aria-label="Current folder"
                    items={[
                      { key: '/', label: bucketName, onClick: () => openFolder('') },
                      ...prefix
                        .split('/')
                        .filter(Boolean)
                        .map((segment, index, parts) => {
                          const value = `${parts.slice(0, index + 1).join('/')}/`
                          return {
                            key: value,
                            label: segment,
                            onClick: () => openFolder(value),
                          }
                        }),
                    ]}
                  />
                  <input
                    ref={fileInputRef}
                    className="storage-ui-file-input"
                    type="file"
                    disabled={!canUpload}
                    name="storage-upload"
                    aria-label="Choose a file to upload"
                    onChange={(event) => {
                      const file = event.currentTarget.files?.[0]
                      if (file) void upload(file)
                    }}
                  />
                </Toolbar>
                {actionError && !objectKey ? (
                  <StatusPanel
                    variant="alert"
                    headline="Transfer failed"
                    detail={actionError}
                    className="storage-ui-status"
                  />
                ) : null}
                <div className="storage-ui-scroll">
                  {selectedBucket?.error ? (
                    <StatusPanel
                      variant="alert"
                      headline="Bucket unavailable"
                      detail={[stageLabel(selectedBucket.error_stage), selectedBucket.error]
                        .filter(Boolean)
                        .join(' · ')}
                      className="storage-ui-status"
                      action={
                        <Button variant="ghost" size="sm" onClick={loadBuckets}>
                          retry
                        </Button>
                      }
                    />
                  ) : listingError ? (
                    <StatusPanel
                      variant="alert"
                      headline={listingError.headline ?? 'Could not load this folder'}
                      detail={listingError.detail}
                      className="storage-ui-status"
                      action={
                        <Button variant="ghost" size="sm" onClick={refreshFolder}>
                          retry
                        </Button>
                      }
                    />
                  ) : null}
                  {bucketBroken || (!listing && (listingError || bucketError)) ? null : listing === null ? (
                    <div className="storage-ui-skeleton listing" role="status" aria-label="Loading objects">
                      <Skeleton />
                      <Skeleton />
                      <Skeleton />
                      <Skeleton />
                    </div>
                  ) : rowCount === 0 ? (
                    <EmptyState
                      compact
                      icon={Folder}
                      title="This folder is empty"
                      description="Upload a file here, or choose another bucket or folder."
                      className="storage-ui-status"
                      action={canUpload ? { label: 'upload file', onClick: () => fileInputRef.current?.click() } : undefined}
                    />
                  ) : (
                    <List className="storage-ui-list">
                      {listing.common_prefixes.map((folder) => (
                        <ListItem
                          key={`folder:${folder}`}
                          leading={<Folder className="storage-ui-folder" />}
                          label={leafName(folder)}
                          description="folder"
                          trailing={<ChevronRight className="iii-ui-icon" />}
                          onClick={() => openFolder(folder)}
                        />
                      ))}
                      {listing.objects.map((object) => (
                        <ListItem
                          key={`object:${object.key}`}
                          selected={object.key === objectKey}
                          aria-current={object.key === objectKey ? 'true' : undefined}
                          leading={<File />}
                          label={leafName(object.key)}
                          description={`${formatBytes(object.size)} · ${new Date(
                            object.last_modified,
                          ).toLocaleDateString()}`}
                          trailing={<ChevronRight className="iii-ui-icon" />}
                          onClick={() => setObjectKey(object.key)}
                        />
                      ))}
                    </List>
                  )}
                  {hasMore ? (
                    <div className="storage-ui-load-more">
                      <Button
                        variant="ghost"
                        size="sm"
                        disabled={!canLoadMore}
                        onClick={() => void loadMore()}
                      >
                        {loadingMore ? 'loading…' : 'load more'}
                      </Button>
                    </div>
                  ) : null}
                </div>
                {transfer && !objectKey ? <StatusBar role="status">{transfer}…</StatusBar> : null}
              </>
            )}
          </section>
        ) : null}

        {showDetail ? (
          <PageMain aria-label="Object details">
            {bucketName === null || objectKey === null ? (
              <EmptyState
                icon={Database}
                title="Select an object"
                description="Browse a bucket and its folders, then select a file to inspect its metadata or create a signed download."
                className="storage-ui-status"
              />
            ) : (
              <div className="storage-ui-inspector">
                <header className="storage-ui-inspector-head">
                  {narrow ? (
                    <IconButton label="Back to folder" onClick={goBack}>
                      <ChevronLeft />
                    </IconButton>
                  ) : null}
                  <File className="storage-ui-inspector-icon" />
                  <div className="storage-ui-inspector-title">
                    <h2>{leafName(objectKey)}</h2>
                    <p title={objectKey}>{objectKey}</p>
                  </div>
                </header>
                <Toolbar aria-label="Object actions" className="storage-ui-inspector-actions">
                  <Button variant="ghost" size="sm" disabled={!canAct} onClick={() => void download()}>
                    <Download /> download
                  </Button>
                  <Button
                    variant="ghost"
                    size="sm"
                    disabled={transfer !== null}
                    onClick={() => void copyText(objectKey)}
                  >
                    copy key
                  </Button>
                  <Button variant="ghost" size="sm" disabled={!canAct} onClick={() => void remove()}>
                    <Trash2 /> delete
                  </Button>
                </Toolbar>
                {actionError ? (
                  <StatusPanel
                    variant="alert"
                    headline="Action failed"
                    detail={actionError}
                    className="storage-ui-status"
                  />
                ) : null}
                {metadata && selectedBucket ? (
                  <ObjectPreview
                    key={JSON.stringify([bucketName, objectKey, metadata.etag])}
                    host={host}
                    bucket={selectedBucket}
                    objectKey={objectKey}
                    metadata={metadata}
                    busy={!canAct}
                    onDownload={() => void download()}
                  />
                ) : null}
                {metadataError ? (
                  <StatusPanel
                    variant="alert"
                    headline={metadataError.headline ?? 'Metadata unavailable'}
                    detail={metadataError.detail}
                    action={
                      <Button variant="ghost" size="sm" onClick={refreshMetadata}>
                        retry metadata
                      </Button>
                    }
                    className="storage-ui-status"
                  />
                ) : metadata === null ? (
                  <div className="storage-ui-skeleton" role="status" aria-label="Loading metadata">
                    <Skeleton />
                    <Skeleton />
                    <Skeleton />
                    <Skeleton />
                  </div>
                ) : (
                  <dl className="storage-ui-facts">
                    <div>
                      <dt>Size</dt>
                      <dd>{formatBytes(metadata.size)}</dd>
                    </div>
                    <div>
                      <dt>Content type</dt>
                      <dd>{metadata.content_type}</dd>
                    </div>
                    <div>
                      <dt>Last modified</dt>
                      <dd>{new Date(metadata.last_modified).toLocaleString()}</dd>
                    </div>
                    <div>
                      <dt>ETag</dt>
                      <dd title={metadata.etag}>{metadata.etag}</dd>
                    </div>
                    <div>
                      <dt>Provider</dt>
                      <dd>{selectedRow?.label ?? 'unknown'}</dd>
                    </div>
                  </dl>
                )}
                {!selectedBucket || bucketBroken ? null : selectedBucket.direct_downloads === false ? (
                  <StatusPanel
                    headline="Through the worker"
                    detail="This bucket cannot sign download links, so downloads are read through the worker in parts and saved from the browser."
                    className="storage-ui-status"
                  />
                ) : (
                  <StatusPanel
                    headline="Direct transfer"
                    detail="Downloads and previews use a short-lived signed URL, so file bytes bypass the inline worker RPC limit."
                    className="storage-ui-status"
                  />
                )}
                {transfer ? <StatusBar role="status">{transfer}…</StatusBar> : null}
              </div>
            )}
          </PageMain>
        ) : null}
      </PageBody>
    </>
  )
}

export function StoragePage({
  host,
  panelSide = 'left',
  tabId = '',
  onRequestClose,
  panelContext,
  commands,
}: { host: Host } & Partial<PageRenderProps>) {
  const { ref: rootRef, narrow } = useContainerNarrow({ below: NARROW_BELOW })
  return (
    <PageShell ref={rootRef} className="storage-ui-shell">
      <PageHeader
        icon={<Database />}
        title="Storage"
        description="Buckets, folders, and objects"
        onClose={onRequestClose}
      />
      <StorageExplorer
        host={host}
        panelSide={panelSide}
        tabId={tabId}
        panelContext={panelContext}
        commands={commands}
        narrow={narrow}
      />
    </PageShell>
  )
}
