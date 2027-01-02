(async () => {
  let state = STATE_HERE;
  const logs = [];
  const log = (...args) => {
    if (logs.length >= 200) return;
    logs.push(args.map((a) => {
      if (typeof a === 'string') return a;
      try { return JSON.stringify(a); } catch { return String(a); }
    }).join(' ').slice(0, 2000));
  };
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const waitFor = async (selector, opts = {}) => {
    const timeout = opts.timeout ?? 10000;
    const start = Date.now();
    while (Date.now() - start < timeout) {
      const el = document.querySelector(selector);
      if (el) return el;
      await sleep(100);
    }
    throw new Error('waitFor timed out after ' + timeout + 'ms: ' + selector);
  };
  // Serialize the envelope, never throwing: a circular or otherwise
  // non-serializable state or result must not turn into a missing envelope.
  // On failure, keep the logs and the error, drop `state` to null, and keep
  // the result only if it serializes on its own.
  const serialize = (ok, result, error) => {
    try {
      return JSON.stringify({ ok, result, error, logs, state });
    } catch (e) {
      let safeResult = null;
      try { JSON.stringify(result); safeResult = result; } catch (_) {}
      return JSON.stringify({
        ok: false,
        result: safeResult,
        error: (error ? error + '; ' : '') + 'value not JSON-serializable: ' + String(e),
        logs,
        state: null,
      });
    }
  };
  let result;
  try {
    result = await (async () => {
CODE_HERE
    })();
  } catch (e) {
    return serialize(false, undefined, String((e && e.stack) || e));
  }
  return serialize(true, result, undefined);
})()