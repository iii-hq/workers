#!/usr/bin/env python3
"""S3 as `moto` plays it, for calls that are signed right, and the token service of Google. It needs `pip install 'moto[s3,server]'`.

`stores.py <port> <bucket>..`. An S3 call with a wrong signature gets a 403."""
import hashlib, hmac, io, sys, urllib.parse
from moto.server import DomainDispatcherApplication, create_backend_app
import werkzeug.serving
SECRET = "storage-secret-1"; OPEN = {"on": False}
def sha(b): return hashlib.sha256(b).hexdigest()
def fault(env, body):
    """What is wrong with the signature of this call, or None."""
    headers = {k.removeprefix("HTTP_").replace("_", "-").lower(): v for k, v in env.items() if k.startswith("HTTP_") or k in ("CONTENT_TYPE", "CONTENT_LENGTH") and v}
    path, _, query = env["REQUEST_URI"].partition("?"); said = headers.get("authorization", ""); asked = urllib.parse.parse_qs(query, keep_blank_values=True); parts = [p for p in query.split("&") if p]
    if said.startswith("AWS4-"): f = dict(p.strip().split("=", 1) for p in said.split(" ", 1)[1].split(",")); at, names, scope, mine = headers["x-amz-date"], f["SignedHeaders"], f["Credential"], f["Signature"]
    elif "X-Amz-Signature" in asked: at, names, scope, mine = (asked[k][0] for k in ("X-Amz-Date", "X-Amz-SignedHeaders", "X-Amz-Credential", "X-Amz-Signature")); parts = [p for p in parts if not p.startswith("X-Amz-Signature=")]
    elif "X-Amz-Signature" in body.decode("latin-1").title(): return None  # A form, which carries a policy.
    else: return "no signature"
    digest = headers.get("x-amz-content-sha256", "UNSIGNED-PAYLOAD"); hashed = digest if said else "UNSIGNED-PAYLOAD"; lines = "".join(f"{n}:{' '.join(headers.get(n, '').split())}\n" for n in names.split(";"))
    if len(digest) == 64 and sha(body) != digest: return "the body has another digest"
    call = "\n".join([env["REQUEST_METHOD"], path, "&".join(sorted(p if "=" in p else p + "=" for p in parts)), lines, names, hashed])
    _, *scope = scope.split("/"); key = ("AWS4" + SECRET).encode()
    for x in scope: key = hmac.new(key, x.encode(), hashlib.sha256).digest()
    return None if hmac.new(key, "\n".join(["AWS4-HMAC-SHA256", at, "/".join(scope), sha(call.encode())]).encode(), hashlib.sha256).hexdigest() == mine else f"another signature is right for\n{call}"
moto = DomainDispatcherApplication(create_backend_app)
def app(env, start):
    body = env["wsgi.input"].read(int(env.get("CONTENT_LENGTH") or 0)) if env.get("HTTP_TRANSFER_ENCODING") != "chunked" else env["wsgi.input"].read()
    env["wsgi.input"] = io.BytesIO(body); env["CONTENT_LENGTH"] = str(len(body))
    if env["PATH_INFO"] == "/token": start("200 OK", [("content-type", "application/json")]); return [b'{"access_token":"t","expires_in":3600,"token_type":"Bearer"}']
    why = fault(env, body) if OPEN["on"] else None
    if why: print(why, flush=True); start("403 Forbidden", [("content-type", "application/xml")]); return [b"<Error><Code>SignatureDoesNotMatch</Code><Message>wrong</Message></Error>"]
    return moto(env, start)
if __name__ == "__main__":
    port = int(sys.argv[1]); server = werkzeug.serving.make_server("127.0.0.1", port, app, threaded=True)
    import threading; threading.Thread(target=server.serve_forever, daemon=True).start()
    import boto3; s3 = boto3.client("s3", endpoint_url=f"http://127.0.0.1:{port}", region_name="us-east-1", aws_access_key_id="x", aws_secret_access_key="x")
    for b in sys.argv[2:]: s3.create_bucket(Bucket=b)
    s3.put_bucket_versioning(Bucket=sys.argv[-1], VersioningConfiguration={"Status": "Enabled"}); OPEN["on"] = True; print("ready", flush=True); threading.Event().wait()
