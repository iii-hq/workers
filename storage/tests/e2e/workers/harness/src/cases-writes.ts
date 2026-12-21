// Write controls added in 0.3.0, through the engine: create-only writes
// (`if_none_match: "*"` → OBJECT_EXISTS), moveObject, deleteObjects, relay
// upload sessions (uploadStart/Chunk/Finish/Abort), the request schemas that
// advertise `if_none_match`, and read-only buckets. tests/e2e/writes.rs runs
// the same controls against each backend directly, GCS included.
import { createHash, randomBytes } from 'node:crypto';
import { forEachProvider, type Provider, type TestCase } from './cases.ts';

function assertEqual<T>(a: T, e: T, label: string): void {
  if (a !== e) throw new Error(`${label}: expected ${JSON.stringify(e)}, got ${JSON.stringify(a)}`);
}
function assertTruthy(c: unknown, m: string): void { if (!c) throw new Error(m); }

/** Keys unique per run: the scratch buckets outlive a run. */
const run = `${Date.now()}`;

/** Whether a JSON schema declares `key` as a property anywhere. */
function declares(schema: unknown, key: string): boolean {
  if (Array.isArray(schema)) return schema.some((item) => declares(item, key));
  if (!schema || typeof schema !== 'object') return false;
  const props = (schema as any).properties;
  if (props && typeof props === 'object' && key in props) return true;
  return Object.values(schema as object).some((value) => declares(value, key));
}

export function buildWriteCases(providers: readonly Provider[]): TestCase[] {
  return [
    {
      name: 'engine::functions::info advertises if_none_match on the create-only writes',
      async run(ctx) {
        for (const id of [
          'storage::putObject', 'storage::copyObject', 'storage::presignUrl',
          'storage::completeMultipartUpload', 'storage::moveObject', 'storage::uploadStart',
        ]) {
          const info = await ctx.call('engine::functions::info', { function_id: id });
          assertTruthy(declares(info, 'if_none_match'), `${id} does not declare if_none_match: ${JSON.stringify(info).slice(0, 400)}`);
        }
        const plain = await ctx.call('engine::functions::info', { function_id: 'storage::deleteObject' });
        assertTruthy(!declares(plain, 'if_none_match'), 'deleteObject has no if_none_match');
      },
    },
    ...forEachProvider('putObject if_none_match: creates once, then OBJECT_EXISTS', providers, async (ctx) => {
      const key = `harness/writes/${run}/create-only.txt`;
      const put = (text: string) => ctx.call('storage::putObject', {
        bucket: ctx.bucket, key, body_base64: ctx.b64(text), content_type: 'text/plain', if_none_match: '*',
      });
      await put('first');
      await ctx.expectError(() => put('second'), 'OBJECT_EXISTS');
      const got = await ctx.call('storage::getObject', { bucket: ctx.bucket, key });
      assertEqual(ctx.fromB64(got.body_base64), 'first', 'the first write stays');
      await ctx.expectError(
        () => ctx.call('storage::putObject', {
          bucket: ctx.bucket, key: `${key}.x`, body_base64: ctx.b64('x'), content_type: 'text/plain', if_none_match: 'etag',
        }),
        'unknown variant',
      );
      await ctx.call('storage::deleteObject', { bucket: ctx.bucket, key });
    }),
    ...forEachProvider('copyObject if_none_match onto a taken key → OBJECT_EXISTS', providers, async (ctx) => {
      const base = `harness/writes/${run}/copy`;
      for (const name of ['src', 'taken']) {
        await ctx.call('storage::putObject', {
          bucket: ctx.bucket, key: `${base}/${name}`, body_base64: ctx.b64(name), content_type: 'text/plain',
        });
      }
      await ctx.expectError(
        () => ctx.call('storage::copyObject', {
          source_bucket: ctx.bucket, source_key: `${base}/src`, bucket: ctx.bucket, key: `${base}/taken`, if_none_match: '*',
        }),
        'OBJECT_EXISTS',
      );
      const copied = await ctx.call('storage::copyObject', {
        source_bucket: ctx.bucket, source_key: `${base}/src`, bucket: ctx.bucket, key: `${base}/new`, if_none_match: '*',
      });
      assertEqual(copied.size, 3, 'copied.size');
      await ctx.call('storage::deleteObjects', { bucket: ctx.bucket, keys: ['src', 'taken', 'new'].map((n) => `${base}/${n}`) });
    }),
    ...forEachProvider('presignUrl PUT if_none_match: the second upload gets 412', providers, async (ctx) => {
      const key = `harness/writes/${run}/signed.txt`;
      const signed = await ctx.call('storage::presignUrl', {
        bucket: ctx.bucket, key, method: 'PUT', content_type: 'text/plain', expires_in_seconds: 60, if_none_match: '*',
      });
      assertEqual(signed.headers?.['Content-Type'], 'text/plain', 'headers lists Content-Type');
      const send = (text: string) => fetch(signed.url, { method: 'PUT', headers: signed.headers, body: text });
      const first = await send('first');
      assertTruthy(first.ok, `first PUT: ${first.status}`);
      const second = await send('second');
      assertEqual(second.status, 412, 'second PUT');
      const got = await ctx.call('storage::getObject', { bucket: ctx.bucket, key });
      assertEqual(ctx.fromB64(got.body_base64), 'first', 'the first upload stays');
      await ctx.expectError(
        () => ctx.call('storage::presignUrl', { bucket: ctx.bucket, key, method: 'GET', if_none_match: '*' }),
        'INVALID_PRESIGN_PARAMS',
      );
      await ctx.call('storage::deleteObject', { bucket: ctx.bucket, key });
    }),
    ...forEachProvider('moveObject renames server-side and refuses a taken key', providers, async (ctx) => {
      const base = `harness/writes/${run}/move`;
      await ctx.call('storage::putObject', {
        bucket: ctx.bucket, key: `${base}/from.txt`, body_base64: ctx.b64('moving'), content_type: 'text/plain',
      });
      await ctx.call('storage::putObject', {
        bucket: ctx.bucket, key: `${base}/taken.txt`, body_base64: ctx.b64('taken'), content_type: 'text/plain',
      });
      await ctx.expectError(
        () => ctx.call('storage::moveObject', {
          bucket: ctx.bucket, source_key: `${base}/from.txt`, key: `${base}/taken.txt`, if_none_match: '*',
        }),
        'OBJECT_EXISTS',
      );
      const moved = await ctx.call('storage::moveObject', {
        bucket: ctx.bucket, source_key: `${base}/from.txt`, key: `${base}/to.txt`, if_none_match: '*',
      });
      assertEqual(moved.size, 6, 'moved.size');
      assertEqual(moved.server_side, true, 'server_side');
      assertEqual(moved.source_deleted, true, 'source_deleted');
      // MinIO (behind s3 and r2 here) ignores If-Match on DeleteObject: the
      // worker's probe finds it and says the source was checked by a HEAD.
      assertEqual(moved.source_check, ctx.provider === 'local' ? 'conditional' : 'head', 'source_check');
      assertEqual(moved.source_error, undefined, 'no source_error');
      assertTruthy(typeof moved.etag === 'string' && moved.etag.length > 0, 'etag');
      const got = await ctx.call('storage::getObject', { bucket: ctx.bucket, key: `${base}/to.txt` });
      assertEqual(ctx.fromB64(got.body_base64), 'moving', 'moved body');
      await ctx.expectError(
        () => ctx.call('storage::headObject', { bucket: ctx.bucket, key: `${base}/from.txt` }),
        'OBJECT_NOT_FOUND',
      );
      await ctx.expectError(
        () => ctx.call('storage::moveObject', { bucket: ctx.bucket, source_key: `${base}/to.txt`, key: `${base}/to.txt` }),
        'CONFIG_ERROR',
      );
      await ctx.call('storage::deleteObjects', { bucket: ctx.bucket, keys: [`${base}/to.txt`, `${base}/taken.txt`] });
    }),
    ...forEachProvider('deleteObjects: deleted and per-key errors', providers, async (ctx) => {
      const base = `harness/writes/${run}/batch`;
      const keys = ['a', 'b', 'c'].map((n) => `${base}/${n}`);
      for (const key of keys) {
        await ctx.call('storage::putObject', { bucket: ctx.bucket, key, body_base64: ctx.b64(key), content_type: 'text/plain' });
      }
      const result = await ctx.call('storage::deleteObjects', {
        bucket: ctx.bucket, keys: [...keys, `${base}/missing`, `${base}/../escape`, keys[0]],
      });
      assertEqual(JSON.stringify(result.deleted), JSON.stringify([...keys, `${base}/missing`]), 'deleted, in request order');
      assertEqual(result.errors.length, 1, `errors: ${JSON.stringify(result.errors)}`);
      assertEqual(result.errors[0].code, 'INVALID_KEY', 'invalid key code');
      for (const key of keys) {
        await ctx.expectError(() => ctx.call('storage::headObject', { bucket: ctx.bucket, key }), 'OBJECT_NOT_FOUND');
      }
      await ctx.expectError(
        () => ctx.call('storage::deleteObjects', { bucket: ctx.bucket, keys: Array.from({ length: 1001 }, (_, i) => `k${i}`) }),
        'CONFIG_ERROR',
      );
    }),
    ...forEachProvider('relay upload: 17 MiB in chunks, sha256, invisible until finished', providers, async (ctx) => {
      const key = `harness/writes/${run}/relay.bin`;
      const data = randomBytes(17 * 1024 * 1024 + 3);
      const sha256 = createHash('sha256').update(data).digest('base64');
      const started = await ctx.call('storage::uploadStart', {
        bucket: ctx.bucket, key, content_type: 'application/octet-stream', size: data.length, if_none_match: '*',
      });
      assertTruthy(String(started.upload_id).length > 0, 'upload_id');
      assertTruthy(started.chunk_bytes > 0 && started.chunk_bytes <= 8 * 1024 * 1024, `chunk_bytes ${started.chunk_bytes}`);
      assertTruthy(Date.parse(started.expires_at) > Date.now(), `expires_at ${started.expires_at}`);
      let offset = 0;
      while (offset < data.length) {
        const chunk = data.subarray(offset, offset + started.chunk_bytes);
        const sent = await ctx.call('storage::uploadChunk', {
          upload_id: started.upload_id, offset, body_base64: chunk.toString('base64'),
        });
        offset += chunk.length;
        assertEqual(sent.received, offset, 'received');
        if (offset < data.length) {
          await ctx.expectError(() => ctx.call('storage::headObject', { bucket: ctx.bucket, key }), 'OBJECT_NOT_FOUND');
        }
      }
      await ctx.expectError(
        () => ctx.call('storage::uploadChunk', { upload_id: started.upload_id, offset: 5, body_base64: ctx.b64('x') }),
        'UPLOAD_OFFSET_MISMATCH',
      );
      const done = await ctx.call('storage::uploadFinish', { upload_id: started.upload_id, sha256 });
      assertEqual(done.size, data.length, 'done.size');
      assertTruthy(String(done.uri ?? '').startsWith('iii://storage/'), `uri ${done.uri}`);
      const head = await ctx.call('storage::headObject', { bucket: ctx.bucket, key });
      assertEqual(head.size, data.length, 'head.size');
      const tail = await ctx.call('storage::getObject', { bucket: ctx.bucket, key, offset: data.length - 4096, length: 4096 });
      assertTruthy(Buffer.from(tail.body_base64, 'base64').equals(data.subarray(data.length - 4096)), 'the tail matches');
      await ctx.expectError(
        () => ctx.call('storage::uploadStart', { bucket: ctx.bucket, key, size: 1, if_none_match: '*' }),
        'OBJECT_EXISTS',
      );
      await ctx.call('storage::deleteObject', { bucket: ctx.bucket, key });
    }),
    ...forEachProvider('relay upload: a wrong sha256 or an abort commits nothing', providers, async (ctx) => {
      const base = `harness/writes/${run}/relay-refused`;
      const bad = await ctx.call('storage::uploadStart', { bucket: ctx.bucket, key: `${base}/bad.txt`, size: 3 });
      await ctx.call('storage::uploadChunk', { upload_id: bad.upload_id, offset: 0, body_base64: ctx.b64('abc') });
      await ctx.expectError(
        () => ctx.call('storage::uploadFinish', {
          upload_id: bad.upload_id, sha256: createHash('sha256').update('xyz').digest('base64'),
        }),
        'CHECKSUM_MISMATCH',
      );
      await ctx.expectError(() => ctx.call('storage::headObject', { bucket: ctx.bucket, key: `${base}/bad.txt` }), 'OBJECT_NOT_FOUND');

      const short = await ctx.call('storage::uploadStart', { bucket: ctx.bucket, key: `${base}/short.txt`, size: 4 });
      await ctx.call('storage::uploadChunk', { upload_id: short.upload_id, offset: 0, body_base64: ctx.b64('ab') });
      await ctx.expectError(() => ctx.call('storage::uploadFinish', { upload_id: short.upload_id }), 'UPLOAD_INCOMPLETE');
      const aborted = await ctx.call('storage::uploadAbort', { upload_id: short.upload_id });
      assertEqual(aborted.aborted, true, 'aborted');
      const again = await ctx.call('storage::uploadAbort', { upload_id: short.upload_id });
      assertEqual(again.aborted, false, 'a second abort finds nothing');
      await ctx.expectError(
        () => ctx.call('storage::uploadChunk', { upload_id: short.upload_id, offset: 2, body_base64: ctx.b64('cd') }),
        'UPLOAD_NOT_FOUND',
      );
      await ctx.expectError(() => ctx.call('storage::headObject', { bucket: ctx.bucket, key: `${base}/short.txt` }), 'OBJECT_NOT_FOUND');
    }),
  ];
}

/** Bucket edits rewrite the worker's configuration: runs with the bucket cases. */
export function buildReadOnlyCases(): TestCase[] {
  return [
    {
      name: 'read_only bucket: listed, readable, every write refused with BUCKET_READ_ONLY',
      async run(ctx) {
        const name = 'harness-ro';
        const entry = { provider: 'local', bucket: name };
        try {
          await ctx.call('storage::saveBucket', { name, bucket: entry });
          await ctx.call('storage::putObject', {
            bucket: name, key: 'kept.txt', body_base64: ctx.b64('kept'), content_type: 'text/plain',
          });
          // Handed out while the bucket was writable: refused once it is not.
          const early = await ctx.call('storage::presignUrl', {
            bucket: name, key: 'early.txt', method: 'PUT', content_type: 'text/plain', expires_in_seconds: 60,
          });
          const relay = await ctx.call('storage::uploadStart', { bucket: name, key: 'relay.txt', size: 2 });
          await ctx.call('storage::uploadChunk', { upload_id: relay.upload_id, offset: 0, body_base64: ctx.b64('r') });
          const saved = await ctx.call('storage::saveBucket', {
            name, previous_name: name, bucket: { ...entry, read_only: true },
          });
          assertEqual(saved.saved, true, `saved (${saved.error})`);
          const listed = await ctx.call('storage::listBuckets', {});
          const ro = listed.buckets.find((b: any) => b.name === name);
          assertEqual(ro?.read_only, true, 'listBuckets read_only');
          const scratch = listed.buckets.find((b: any) => b.name === 'scratch-local');
          assertEqual(scratch?.read_only, false, 'scratch-local is writable');
          const got = await ctx.call('storage::getObject', { bucket: name, key: 'kept.txt' });
          assertEqual(ctx.fromB64(got.body_base64), 'kept', 'reads still work');
          const signedGet = await ctx.call('storage::presignUrl', { bucket: name, key: 'kept.txt', method: 'GET' });
          assertTruthy(typeof signedGet.url === 'string', 'presigned GET still works');
          const writes: Array<[string, unknown]> = [
            ['storage::putObject', { bucket: name, key: 'x', body_base64: ctx.b64('x'), content_type: 'text/plain' }],
            ['storage::deleteObject', { bucket: name, key: 'kept.txt' }],
            ['storage::deleteObjects', { bucket: name, keys: ['kept.txt'] }],
            ['storage::moveObject', { bucket: name, source_key: 'kept.txt', key: 'moved.txt' }],
            ['storage::copyObject', { source_bucket: name, source_key: 'kept.txt', bucket: name, key: 'copy.txt' }],
            ['storage::presignUrl', { bucket: name, key: 'x', method: 'PUT', content_type: 'text/plain' }],
            ['storage::presignPost', { bucket: name, key: 'x', content_type: 'text/plain' }],
            ['storage::uploadStart', { bucket: name, key: 'x', size: 1 }],
            ['storage::createMultipartUpload', { bucket: name, key: 'x', content_type: 'text/plain', metadata: {} }],
          ];
          for (const [id, payload] of writes) {
            await ctx.expectError(() => ctx.call(id, payload), 'BUCKET_READ_ONLY');
          }
          const late = await fetch(early.url, { method: 'PUT', body: 'late', headers: early.headers });
          assertEqual(late.status, 403, 'a PUT URL signed before read_only');
          await ctx.expectError(() => ctx.call('storage::headObject', { bucket: name, key: 'early.txt' }), 'OBJECT_NOT_FOUND');
          await ctx.expectError(
            () => ctx.call('storage::uploadChunk', { upload_id: relay.upload_id, offset: 1, body_base64: ctx.b64('s') }),
            'BUCKET_READ_ONLY',
          );
          // Every later call is told why the session ended, not only the first.
          await ctx.expectError(
            () => ctx.call('storage::uploadFinish', { upload_id: relay.upload_id }),
            'BUCKET_READ_ONLY',
          );
          const aborted = await ctx.call('storage::uploadAbort', { upload_id: relay.upload_id });
          assertEqual(aborted.aborted, false, 'nothing is left to abort');
          // Copying out of a read-only bucket is a read.
          await ctx.call('storage::copyObject', {
            source_bucket: name, source_key: 'kept.txt', bucket: 'scratch-local', key: `harness/writes/${run}/from-ro.txt`,
          });
          await ctx.call('storage::deleteObject', { bucket: 'scratch-local', key: `harness/writes/${run}/from-ro.txt` });
        } finally {
          await ctx.call('storage::deleteBucket', { name }).catch(() => undefined);
        }
      },
    },
  ];
}
