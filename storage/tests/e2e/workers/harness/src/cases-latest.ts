// The newest files: latestObjects and the calls of on-latest-changed.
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

/** Ask until the bucket is not being read any more. */
async function latest(ctx: CaseContext, request: object = {}): Promise<any> {
  const deadline = Date.now() + 20_000;
  for (;;) {
    const answer = await ctx.call('storage::latestObjects', { buckets: [ctx.bucket], ...request });
    const state = answer.buckets[0].state;
    if (state === 'ready') return answer;
    if (state === 'failed') throw new Error(`failed: ${JSON.stringify(answer.buckets[0].error)}`);
    if (Date.now() > deadline) throw new Error('the reading does not end');
    await sleep(100);
  }
}

const keysOf = (answer: any): string[] => answer.objects.map((o: any) => o.key);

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
      assertEqual(JSON.stringify(objects[4].rest), '{"prefix":"harness/latest-run/","files":3}', 'rest');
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
      const fn = ctx.iii.registerFunction(target, async (event: any) => {
        if (event.bucket === ctx.bucket) calls.push(event.event_id);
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
