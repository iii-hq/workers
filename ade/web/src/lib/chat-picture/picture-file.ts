import { spotsOf } from './veil'

/**
 * The picture behind the chat: one file of the person's own, kept in this
 * browser and nowhere else.
 *
 * It is drawn again before it is kept. What is kept is a plain picture: no
 * place or camera from the file, nothing that could load or run something.
 */
export interface ChatPicture {
  id: string
  blob: Blob
  /** Its outermost colours, for the veil. */
  spots: string[]
}

export const PICTURE_TYPES = ['image/jpeg', 'image/png', 'image/webp']
const MAX_BYTES = 30 * 1024 * 1024
/** Enough for a wide screen; a phone's photo has twice that. */
const LONGEST_SIDE = 2560
/** Fine enough for the lights of a city at night, about 5 px on the page. */
const SPOT_SIDE = 256

function draw(bitmap: ImageBitmap, longest: number): HTMLCanvasElement {
  const scale = Math.min(1, longest / Math.max(bitmap.width, bitmap.height))
  const canvas = document.createElement('canvas')
  canvas.width = Math.max(1, Math.round(bitmap.width * scale))
  canvas.height = Math.max(1, Math.round(bitmap.height * scale))
  const context = canvas.getContext('2d')
  if (!context) throw new Error('no canvas')
  // What is see-through in it would show the veil's colour or none; black and
  // white alike have to read, so it gets a plain ground.
  context.fillStyle = '#808080'
  context.fillRect(0, 0, canvas.width, canvas.height)
  context.imageSmoothingQuality = 'high'
  context.drawImage(bitmap, 0, 0, canvas.width, canvas.height)
  return canvas
}

const encode = (canvas: HTMLCanvasElement): Promise<Blob> =>
  new Promise((resolve, reject) =>
    canvas.toBlob(
      (blob) => (blob ? resolve(blob) : reject(new Error('no picture'))),
      'image/jpeg',
      0.86,
    ),
  )

/** The picture ready to be kept, or one sentence why not. */
export async function readPicture(file: File): Promise<ChatPicture | string> {
  if (!PICTURE_TYPES.includes(file.type)) {
    return 'Only JPEG, PNG and WebP pictures work here.'
  }
  if (file.size > MAX_BYTES) return 'This picture is larger than 30 MB.'
  let bitmap: ImageBitmap | null = null
  try {
    bitmap = await createImageBitmap(file)
    const blob = await encode(draw(bitmap, LONGEST_SIDE))
    const small = draw(bitmap, SPOT_SIDE)
    const { data } = small
      .getContext('2d')
      ?.getImageData(0, 0, small.width, small.height) ?? { data: [] }
    return { id: crypto.randomUUID(), blob, spots: spotsOf(data) }
  } catch {
    return "This picture can't be read."
  } finally {
    bitmap?.close()
  }
}

const DATABASE = 'iii-chat-picture'
const STORE = 'picture'
const KEY = 'chat'

function database(): Promise<IDBDatabase> {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(DATABASE, 1)
    request.onupgradeneeded = () => request.result.createObjectStore(STORE)
    request.onsuccess = () => resolve(request.result)
    request.onerror = () => reject(request.error)
    request.onblocked = () => reject(new Error('blocked'))
  })
}

async function run<T>(
  mode: IDBTransactionMode,
  ask: (store: IDBObjectStore) => IDBRequest<T>,
): Promise<T> {
  const db = await database()
  try {
    return await new Promise<T>((resolve, reject) => {
      const transaction = db.transaction(STORE, mode)
      const request = ask(transaction.objectStore(STORE))
      // Kept only once the transaction is through: a full disk ends it late.
      transaction.oncomplete = () => resolve(request.result)
      transaction.onerror = () => reject(transaction.error)
      transaction.onabort = () => reject(transaction.error)
    })
  } finally {
    db.close()
  }
}

export const keepPicture = (picture: ChatPicture): Promise<unknown> =>
  run('readwrite', (store) => store.put(picture, KEY))

export const forgetPicture = (): Promise<unknown> =>
  run('readwrite', (store) => store.delete(KEY))

/** The kept picture, if it is the one asked for. */
export async function loadPicture(id: string): Promise<ChatPicture | null> {
  const found = await run<Partial<ChatPicture> | undefined>(
    'readonly',
    (store) => store.get(KEY),
  )
  if (found?.id !== id || !(found.blob instanceof Blob)) return null
  if (!Array.isArray(found.spots)) return null
  return found as ChatPicture
}
