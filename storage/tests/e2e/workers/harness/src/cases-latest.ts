// The newest files (latestObjects and the calls of on-latest-changed) and
// thumbnails.
import { deflateSync } from 'node:zlib';
import { forEachProvider, type CaseContext, type Provider, type TestCase } from './cases.ts';

function assertEqual<T>(a: T, e: T, label: string): void {
  if (a !== e) throw new Error(`${label}: expected ${JSON.stringify(e)}, got ${JSON.stringify(a)}`);
}
function assertTruthy(c: unknown, m: string): void { if (!c) throw new Error(m); }

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

async function put(ctx: CaseContext, key: string, body: string | Buffer, type = 'text/plain'): Promise<any> {
  return ctx.call('storage::putObject', {
    bucket: ctx.bucket, key, body_base64: ctx.b64(body), content_type: type,
  });
}

async function remove(ctx: CaseContext, keys: string[]): Promise<void> {
  await ctx.call('storage::deleteObjects', { bucket: ctx.bucket, keys });
}

/** Ask until the bucket is not being read any more. A `refresh` is asked for
 * once: each one would begin a reading of its own. */
async function latest(ctx: CaseContext, request: Record<string, unknown> = {}): Promise<any> {
  const deadline = Date.now() + 20_000;
  let refresh = request.refresh;
  for (;;) {
    const answer = await ctx.call('storage::latestObjects', { buckets: [ctx.bucket], ...request, refresh });
    refresh = undefined;
    const state = answer.buckets[0].state;
    if (state === 'ready') return answer;
    if (state === 'failed') throw new Error(`failed: ${JSON.stringify(answer.buckets[0].error)}`);
    if (Date.now() > deadline) throw new Error('the reading does not end');
    await sleep(100);
  }
}

const keysOf = (answer: any): string[] => answer.objects.map((o: any) => o.key);

/** A PNG of `width` x `height`, one colour a column. */
function png(width: number, height: number): Buffer {
  const table = Array.from({ length: 256 }, (_, n) => {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
    return c >>> 0;
  });
  const chunk = (name: string, body: Buffer): Buffer => {
    const data = Buffer.concat([Buffer.from(name), body]);
    let crc = 0xffffffff;
    for (const byte of data) crc = table[(crc ^ byte) & 0xff]! ^ (crc >>> 8);
    const size = Buffer.alloc(4);
    size.writeUInt32BE(body.length);
    const check = Buffer.alloc(4);
    check.writeUInt32BE((crc ^ 0xffffffff) >>> 0);
    return Buffer.concat([size, data, check]);
  };
  const row = Buffer.alloc(1 + width * 3);
  for (let x = 0; x < width; x++) row.set([x % 256, 80, 160], 1 + x * 3);
  const header = Buffer.alloc(13);
  header.writeUInt32BE(width, 0);
  header.writeUInt32BE(height, 4);
  header.set([8, 2, 0, 0, 0], 8);
  return Buffer.concat([
    Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
    chunk('IHDR', header),
    chunk('IDAT', deflateSync(Buffer.concat(Array(height).fill(row)))),
    chunk('IEND', Buffer.alloc(0)),
  ]);
}

// 48 x 32 as stored, turned by its EXIF block to 32 x 48, with a camera's name
// and a made-up position.
const PHOTO = Buffer.from(
  [
    '/9j/4AAQSkZJRgABAQAAAQABAAD/4QCsRXhpZgAATU0AKgAAAAgAAwEPAAIAAAALAAAAMgESAAMAAAABAAYAAIglAAQAAAABAAAA',
    'PgAAAABBY21lQ2FtZXJhAAAABAABAAIAAAACUwAAAAACAAUAAAADAAAAdAADAAIAAAACVwAAAAAEAAUAAAADAAAAjAAAAAAAAAAK',
    'AAAAAQAAABQAAAABAAAAHgAAAAEAAAABAAAAAQAAAAIAAAABAAAAAwAAAAH/2wBDAA0JCgsKCA0LCgsODg0PEyAVExISEyccHhcg',
    'LikxMC4pLSwzOko+MzZGNywtQFdBRkxOUlNSMj5aYVpQYEpRUk//2wBDAQ4ODhMREyYVFSZPNS01T09PT09PT09PT09PT09PT09P',
    'T09PT09PT09PT09PT09PT09PT09PT09PT09PT09PT0//wAARCAAgADADASIAAhEBAxEB/8QAFgABAQEAAAAAAAAAAAAAAAAAAAUG',
    '/8QAFBABAAAAAAAAAAAAAAAAAAAAAP/EABYBAQEBAAAAAAAAAAAAAAAAAAYHBf/EABkRAQADAQEAAAAAAAAAAAAAAAAGQ4LBwv/a',
    'AAwDAQACEQMRAD8Az4DGUkQl1CMYndn0KSarXAAxFV0BHVVEJdQjGJ3Z9Ckmq1wAMRV//9k=',
  ].join(''),
  'base64',
);

export function buildLatestCases(providers: readonly Provider[]): TestCase[] {
  return [
    ...forEachProvider('latestObjects: the last put comes first, and goes when deleted', providers, async (ctx) => {
      const before = (await latest(ctx)).buckets[0];
      assertEqual(before.all, true, 'all');
      const key = 'harness/latest/one.txt';
      const done = await put(ctx, key, 'one');
      const answer = await latest(ctx);
      const [first] = answer.objects;
      assertEqual(first.key, key, 'the newest');
      assertEqual(first.bucket, ctx.bucket, 'its bucket');
      assertEqual(first.size, 3, 'its size');
      assertEqual(first.etag, done.etag, 'its etag');
      assertEqual(first.content_type, 'text/plain', 'its type, which the put told');
      assertEqual(first.uri, `iii://storage/${ctx.bucket}/${key}`, 'its uri');
      const [bucket] = answer.buckets;
      assertEqual(bucket.files, before.files + 1, 'one more file');
      assertEqual(bucket.latest_at, first.last_modified, 'latest_at');
      assertEqual(bucket.folders[0].prefix, 'harness/', 'the newest folder');
      // The provider's own listing says the same.
      const read = await latest(ctx, { refresh: true });
      assertEqual(read.objects[0].key, key, 'the newest, read again');
      assertEqual(read.objects[0].etag, done.etag, 'the etag, read again');
      assertEqual(read.buckets[0].files, before.files + 1, 'files, read again');
      await remove(ctx, [key]);
      const after = await latest(ctx);
      assertTruthy(!keysOf(after).includes(key), 'a deleted file is gone');
      assertEqual(after.buckets[0].files, before.files, 'and counts no more');
    }),
    ...forEachProvider('latestObjects: copies, moves and signed uploads', providers, async (ctx) => {
      await latest(ctx);
      const [from, copy, moved] = ['from', 'copy', 'moved'].map((name) => `harness/latest-doors/${name}.txt`) as [string, string, string];
      await put(ctx, from, 'x');
      await ctx.call('storage::copyObject', {
        source_bucket: ctx.bucket, source_key: from, bucket: ctx.bucket, key: copy,
      });
      assertEqual(keysOf(await latest(ctx))[0], copy, 'a copy');
      await ctx.call('storage::moveObject', { bucket: ctx.bucket, source_key: from, key: moved });
      const answer = await latest(ctx);
      assertEqual(keysOf(answer)[0], moved, 'a move');
      assertTruthy(!keysOf(answer).includes(from), 'its source is gone');
      const signed = 'harness/latest-doors/signed.txt';
      const { url } = await ctx.call('storage::presignUrl', {
        bucket: ctx.bucket, key: signed, method: 'PUT', content_type: 'text/plain', expires_in_seconds: 60,
      });
      const sent = await fetch(url, { method: 'PUT', body: 'signed', headers: { 'content-type': 'text/plain' } });
      assertTruthy(sent.ok, `signed upload: ${sent.status}`);
      // Straight to a cloud provider: only a reading tells.
      const request = ctx.provider === 'local' ? {} : { refresh: true };
      assertEqual(keysOf(await latest(ctx, request))[0], signed, 'a signed upload');
      await remove(ctx, [copy, moved, signed]);
    }),
    ...forEachProvider('latestObjects: runs, pages and covers', providers, async (ctx) => {
      await latest(ctx);
      const keys = Array.from({ length: 7 }, (_, n) => `harness/latest-run/${n}.log`);
      for (const key of keys) {
        await put(ctx, key, key);
        await sleep(5);
      }
      const last = 'harness/latest-other/last.md';
      await put(ctx, last, 'last');
      const { objects } = await latest(ctx);
      const newest = [last, ...[...keys].reverse().slice(0, 4)];
      assertEqual(objects.slice(0, 5).map((o: any) => o.key).join(), newest.join(), 'the newest five');
      assertEqual(objects[4].rest?.prefix, 'harness/latest-run/', 'rest.prefix');
      assertEqual(objects[4].rest?.files, 3, 'rest.files');
      assertTruthy(objects.slice(0, 4).every((o: any) => o.rest === undefined), 'only the last has it');
      // Two at a time, while more arrives.
      const seen: string[] = [];
      let page = await latest(ctx, { limit: 2 });
      for (let n = 0; n < 2; n++) {
        seen.push(...keysOf(page));
        await put(ctx, `harness/latest-run/new-${n}.log`, 'new');
        page = await latest(ctx, { limit: 2, before: page.next_cursor });
      }
      seen.push(...keysOf(page));
      assertEqual(seen.slice(0, 5).join(), newest.join(), 'three pages');
      const covers = await latest(ctx, { per_bucket: 2 });
      assertEqual(covers.objects.length, 2, 'per_bucket');
      await remove(ctx, [...keys, last, 'harness/latest-run/new-0.log', 'harness/latest-run/new-1.log']);
    }),
    ...forEachProvider('latestObjects: what makes no sense', providers.slice(0, 1), async (ctx) => {
      for (const request of [{ limit: 0 }, { limit: 201 }, { per_bucket: 0 }, { before: 'nonsense' }, { bucket: ctx.bucket }]) {
        await ctx.expectError(() => ctx.call('storage::latestObjects', request), 'CONFIG_ERROR');
      }
      const { objects, buckets } = await ctx.call('storage::latestObjects', { buckets: ['nowhere'] });
      assertEqual(objects.length, 0, 'no objects');
      assertEqual(buckets[0].state, 'failed', 'state');
      assertEqual(buckets[0].error.code, 'UNKNOWN_BUCKET', 'error');
    }),
    ...forEachProvider('on-latest-changed is called for each change, and not at every write', providers, async (ctx) => {
      await latest(ctx);
      const calls: string[] = [];
      const target = `harness::on_latest_changed_${ctx.provider}`;
      // The engine's own observation: the event is its `input`.
      const fn = ctx.iii.registerFunction(target, async ({ input }: any) => {
        if (input.bucket === ctx.bucket) calls.push(input.event_id);
        return null;
      });
      const observer = ctx.iii.observe('storage::on-latest-changed', target);
      try {
        await observer.ready();
        await sleep(1_500);
        calls.length = 0;
        const began = Date.now();
        await put(ctx, 'harness/latest-told/0.txt', 'x');
        while (calls.length === 0 && Date.now() - began < 3_000) await sleep(5);
        assertTruthy(calls.length > 0, 'nobody called');
        const keys = Array.from({ length: 30 }, (_, n) => `harness/latest-told/${n}.txt`);
        for (const key of keys) await put(ctx, key, key);
        await remove(ctx, keys);
        await sleep(1_500);
        const seconds = (Date.now() - began) / 1_000;
        assertTruthy(calls.length >= 2, 'what came after the first call is told too');
        assertTruthy(calls.length <= seconds + 1, `${calls.length} calls in ${seconds} s`);
        assertEqual(new Set(calls).size, calls.length, 'event ids');
      } finally {
        await observer.dispose();
        fn.unregister();
      }
    }),
  ];
}

export function buildThumbnailCases(providers: readonly Provider[]): TestCase[] {
  return [
    ...forEachProvider('thumbnail: a smaller copy, kept until the object changes', providers, async (ctx) => {
      // The wrong ending and the wrong type: the bytes say what it is.
      const key = 'harness/thumbnail/picture.txt';
      const done = await put(ctx, key, png(1_000, 500));
      const small = await ctx.call('storage::thumbnail', { bucket: ctx.bucket, key, edge: 320 });
      assertEqual(`${small.width}x${small.height}`, '320x160', 'size');
      assertEqual(`${small.source_width}x${small.source_height}`, '1000x500', 'the original');
      assertEqual(small.content_type, 'image/jpeg', 'content_type');
      assertEqual(small.etag, done.etag, 'etag');
      assertEqual(Buffer.from(small.body_base64, 'base64').readUInt16BE(0), 0xffd8, 'a JPEG');
      const again = await ctx.call('storage::thumbnail', { bucket: ctx.bucket, key, edge: 320 });
      assertEqual(again.body_base64, small.body_base64, 'the same again');
      assertEqual((await ctx.call('storage::thumbnail', { bucket: ctx.bucket, key })).width, 640, 'the default edge');
      await put(ctx, key, png(500, 1_000));
      const changed = await ctx.call('storage::thumbnail', { bucket: ctx.bucket, key, edge: 320 });
      assertEqual(`${changed.width}x${changed.height}`, '160x320', 'the new version');
      await remove(ctx, [key]);
      await ctx.expectError(() => ctx.call('storage::thumbnail', { bucket: ctx.bucket, key, edge: 320 }), 'OBJECT_NOT_FOUND');
    }),
    ...forEachProvider('thumbnail: a photo comes upright and without its metadata', providers, async (ctx) => {
      const key = 'harness/thumbnail/photo.jpg';
      await put(ctx, key, PHOTO, 'image/jpeg');
      const small = await ctx.call('storage::thumbnail', { bucket: ctx.bucket, key, edge: 320 });
      assertEqual(`${small.width}x${small.height}`, '32x48', 'upright, not larger');
      const bytes = Buffer.from(small.body_base64, 'base64');
      assertTruthy(PHOTO.includes('AcmeCamera') && PHOTO.includes('Exif'), 'the photo has metadata');
      assertTruthy(!bytes.includes('AcmeCamera') && !bytes.includes('Exif'), 'the thumbnail has none');
      await remove(ctx, [key]);
    }),
    ...forEachProvider('thumbnail: what is refused', providers, async (ctx) => {
      const key = 'harness/thumbnail/page.png';
      const picture = png(8, 8);
      for (const body of [Buffer.from('<html>'), Buffer.alloc(0), picture.subarray(0, 50)]) {
        await put(ctx, key, body, 'image/png');
        await ctx.expectError(() => ctx.call('storage::thumbnail', { bucket: ctx.bucket, key }), 'THUMBNAIL_UNSUPPORTED');
      }
      await ctx.expectError(() => ctx.call('storage::thumbnail', { bucket: ctx.bucket, key, edge: 100 }), 'CONFIG_ERROR');
      await ctx.expectError(() => ctx.call('storage::thumbnail', { bucket: 'nowhere', key }), 'UNKNOWN_BUCKET');
      await remove(ctx, [key]);
    }),
  ];
}
