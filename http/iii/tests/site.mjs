// As `site` it has routes, and as `client` it asks for them over HTTP.
//   client::ask  { n, how }   POST /echo/<n>: `echo` answers with a value, `stream` reads and writes channels
import { randomUUID } from 'node:crypto';
import { connect, sleep } from './wire.mjs';
const me = await connect(process.env.NAME), at = process.env.AT;
const channel = (end, dir) => new Promise((done, no) => {
  const ws = new WebSocket(`${process.env.III_URL.replace(/\/$/, '')}/ws/channels/${end.channel_id}?key=${encodeURIComponent(end.access_key)}&dir=${dir}`);
  ws.binaryType = 'arraybuffer'; ws.heard = []; ws.onmessage = (e) => ws.heard.push(typeof e.data === 'string' ? e.data : Buffer.from(e.data));
  ws.over = new Promise((r) => { ws.onclose = r; }); ws.onopen = () => done(ws); ws.onerror = () => no(Error('no channel'));
});
if (process.env.NAME === 'site') {
  await me.serves({
    'site::echo': (d) => ({ status_code: 201, headers: { 'x-n': d.path_params.n }, body: { n: d.path_params.n, body: d.body, q: d.query_params.q } }),
    'site::stream': async (d) => {
      const body = await channel(d.request_body, 'read'); await body.over;
      const out = await channel(d.response, 'write');
      out.send(JSON.stringify({ type: 'set_status', status_code: 202 })); out.send(JSON.stringify({ type: 'set_headers', headers: { 'x-n': d.path_params.n, 'content-type': 'text/plain' } }));
      for (const part of ['a', 'b', 'c']) { out.send(Buffer.from(part)); await sleep(5); }
      out.send(Buffer.concat(body.heard)); out.close(); await out.over; return null;
    },
  });
  for (const how of ['echo', 'stream']) me.raw({ type: 'observe', id: randomUUID(), source: { function_id: 'http::on-request', args: { method: 'POST', path: `/${how}/:n` } }, target: { function_id: `site::${how}` } });
} else {
  // A connection for each: one that is kept can be closed by its idle end just when the next request leaves, as HTTP is.
  const ask = async (path, more) => {
    for (const until = Date.now() + 10000; ; await sleep(20)) {
      try {
        const r = await fetch(at + path, { ...more, headers: { 'content-type': 'application/json', connection: 'close' } });
        return { status: r.status, n: r.headers.get('x-n'), text: await r.text() };
      } catch (e) { const code = e.cause?.code; if (code !== 'ECONNREFUSED' || Date.now() > until) throw Error(`${path.split('/')[1]} ${code}: ${e.cause?.message ?? e}`); } // nobody listens: nothing was asked
    }
  };
  await me.serves({
    'client::ask': ({ n, how }) => ask(`/${how}/${n}?q=a%20b`, { method: 'POST', body: JSON.stringify({ n, text: 'é' }) }),
    'client::nothing': async () => (await ask('/nothing')).status,
  });
}
