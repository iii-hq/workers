# The functions of storage on four kinds of bucket: S3 as `moto` plays it (`stores.py`, with STORES_PYTHON, a Python that has
# moto), Google's as `fake-gcs-server` does (GCS_SERVER, that program), R2 on the first of them, and the disk.
import base64, hashlib, http.client, urllib.parse, urllib.request
def b64(t): return base64.b64encode(t if isinstance(t, bytes) else t.encode()).decode()
def port():
    with socket.socket() as x: x.bind(("127.0.0.1", 0)); return x.getsockname()[1]
KEY = subprocess.run(["openssl", "genpkey", "-algorithm", "RSA", "-pkeyopt", "rsa_keygen_bits:2048"], capture_output=True, text=True).stdout
def stores(m):
    s3, gcs = port(), port(); m.env |= {"S3": f"http://127.0.0.1:{s3}", "GCS": f"http://127.0.0.1:{gcs}"}
    m.start("stores", [os.environ["STORES_PYTHON"], tests + "/stores.py", str(s3), "docs", "other", "flare", "kept"])
    m.start("google", [os.environ["GCS_SERVER"], "-scheme=http", "-host=127.0.0.1", f"-port={gcs}", "-backend=memory", f"-public-host=127.0.0.1:{gcs}", f"-external-url=http://127.0.0.1:{gcs}", "-log-level=warn"])
    end = time.time() + 20
    while "ready" not in open(f"{m.d}/stores.log").read() and time.time() < end: time.sleep(.1)
    for b in ("gdocs", "gother"): urllib.request.urlopen(urllib.request.Request(f"http://127.0.0.1:{gcs}/storage/v1/b?project=x", json.dumps({"name": b}).encode(), {"content-type": "application/json"})).read()
def configured(m):
    aws = {"provider": "s3", "region": "us-east-1", "endpoint_url": m.env["S3"], "force_path_style": True, "access_key_id": "AKIDSTORAGE", "secret_access_key": "storage-secret-1"}
    google = {"provider": "gcs", "endpoint_url": m.env["GCS"], "credentials_json": json.dumps({"type": "service_account", "project_id": "p", "private_key_id": "k", "private_key": KEY, "client_email": "me@p.iam.gserviceaccount.com", "client_id": "1", "token_uri": m.env["S3"] + "/token"})}
    m.settings("storage", {"buckets": {
        "s3": {**aws, "bucket": "docs"}, "s3b": {**aws, "bucket": "other"}, "kept": {**aws, "bucket": "kept"}, "wrong": {**aws, "bucket": "docs", "secret_access_key": "not-it"}, "gone": {**aws, "bucket": "nobody-has-it"}, "sealed": {**aws, "bucket": "docs", "read_only": True}, "away": {**aws, "bucket": "docs", "endpoint_url": "http://127.0.0.1:1"},
        "r2": {"provider": "r2", "bucket": "flare", "account_id": "a1", "endpoint_url": m.env["S3"], "access_key_id": "AKIDSTORAGE", "secret_access_key": "storage-secret-1"},
        "gcs": {**google, "bucket": "gdocs"}, "gcsb": {**google, "bucket": "gother"}, "disk": {"provider": "local", "bucket": "disk"}, "diskb": {"provider": "local", "bucket": "diskb"}}})
    time.sleep(1)
def f(name, /, **a): return ["storage::" + name, a]
def web(m, url, method="GET", body=None, headers={}):
    """What a browser gets there."""
    u = urllib.parse.urlsplit(url); c = http.client.HTTPConnection(u.hostname, u.port, timeout=20); c.request(method, u.path + "?" + u.query, body, headers); r = c.getresponse(); got = r.read().decode("latin-1"); c.close()
    return {"status": r.status, "body": got, **{k: r.headers.get("content-" + k) for k in ("type", "disposition")}, "etag": r.headers.get("etag")} if r.status < 300 else {"status": r.status, "says": got.partition("<RequestId")[0]}
def signed(bucket, key, method, body=None, headers={}, **more):
    def go(m, said):
        s = m.call(*f("presignUrl", bucket=bucket, key=key, method=method, **more))
        return {"signed": {k: v for k, v in s.items() if k != "url"}, "got": web(m, s["url"], "GET" if method == "GET" else "PUT", body, s.get("headers") or {} | headers) if "url" in s else None}
    return go
def posted(bucket, key, size, **more):
    def go(m, said):
        s = m.call(*f("presignPost", bucket=bucket, key=key, content_type="text/plain", **more))
        if "url" not in s: return s
        mark = "xMARKx"; form = "".join(f'--{mark}\r\nContent-Disposition: form-data; name="{k}"\r\n\r\n{v}\r\n' for k, v in s["fields"].items()) + f'--{mark}\r\nContent-Disposition: form-data; name="file"; filename="a.txt"\r\nContent-Type: text/plain\r\n\r\n{"z" * size}\r\n--{mark}--\r\n'
        return {"fields": sorted(s["fields"]), "got": web(m, s["url"], "POST", form.encode(), {"content-type": f"multipart/form-data; boundary={mark}"})["status"]}
    return go
def parts(bucket, key, **more):
    def go(m, said):
        up = m.call(*f("createMultipartUpload", bucket=bucket, key=key, content_type="text/plain", metadata={"a": "1"}))
        if "upload_id" not in up: return up
        ref = {"bucket": bucket, "key": key, "upload_id": up["upload_id"]}; out, done = [], []
        for n, b in ((1, b"a" * 5242880), (2, b"the end")):
            sum_ = base64.b64encode(hashlib.sha256(b).digest()).decode(); s = m.call(*f("presignUploadPart", **ref, part_number=n, size=len(b), checksum_sha256=sum_, expires_in_seconds=600))
            if "url" not in s: out.append(s); continue
            got = web(m, s["url"], "PUT", b, s.get("headers") or {}); out.append([got, sorted(s.get("headers") or {})]); done.append({"part_number": n, "etag": got.get("etag"), "checksum_sha256": sum_, "size": len(b)})
        listed = m.call(*f("listMultipartParts", **ref)); out.append([{k: v for k, v in p.items() if k != "last_modified"} for p in listed["parts"]] if "parts" in listed else listed)
        out.append(m.call(*f("completeMultipartUpload", **ref, parts=done, **more))); out.append(m.call(*f("headObject", bucket=bucket, key=key))); out.append(m.call(*f("getObject", bucket=bucket, key=key, offset=5242878, length=6)))
        again = m.call(*f("createMultipartUpload", bucket=bucket, key=key + "2", content_type="text/plain", metadata={})); out.append(m.call(*f("abortMultipartUpload", bucket=bucket, key=key + "2", upload_id=again.get("upload_id", "x")))); return out
    return go
def relayed(bucket, key, size=12 << 20, **more):
    """In chunks through the worker."""
    def go(m, said):
        whole = bytes(range(256)) * (size // 256); up = m.call(*f("uploadStart", bucket=bucket, key=key, content_type="a/b", size=size, **more)); out = [{k: v for k, v in up.items() if k not in ("upload_id", "expires_at")}]
        if "upload_id" not in up: return out
        for at in range(0, size, up["chunk_bytes"]): out.append(said_by(m, "uploadChunk", upload_id=up["upload_id"], offset=at, body_base64=b64(whole[at:at + up["chunk_bytes"]])))
        out.append(said_by(m, "uploadFinish", upload_id=up["upload_id"], sha256=base64.b64encode(hashlib.sha256(whole).digest()).decode())); out.append(m.call(*f("headObject", bucket=bucket, key=key))); out.append(m.call(*f("getObject", bucket=bucket, key=key, offset=size - 4, length=4))); return out
    return go
ASK = "import json, os, sys\nfrom iii import register_worker\nw = register_worker(sys.argv[1])\ntry: print(json.dumps(w.trigger({'function_id': sys.argv[2], 'payload': json.load(sys.stdin), 'timeout_ms': 60000})), flush=True)\nexcept Exception as e: print(json.dumps({'erred': str(e)}), flush=True)\nos._exit(0)"
def said_by(m, name, **a):
    """For what no command line holds. PYTHON has the SDK."""
    r = subprocess.run([os.environ["PYTHON"], "-c", ASK, m.url, "storage::" + name], env=env, input=json.dumps(a), capture_output=True, text=True)
    return json.loads(r.stdout.splitlines()[-1]) if r.stdout else {"erred": r.stderr[-400:]}
def objects(b, other):
    """What every kind of bucket does."""
    o = {"bucket": b}
    return [f("putObject", **o, key="a.txt", body_base64=b64("one"), content_type="text/plain", cache_control="max-age=5", metadata={"who": "me"}), f("headObject", **o, key="a.txt"), f("getObject", **o, key="a.txt"),
     *[f("getObject", **o, key="a.txt", **r) for r in ({"offset": 1}, {"offset": 1, "length": 1}, {"offset": 9}, {"length": 0})],
     f("putObject", **o, key="a.txt", body_base64=b64("two"), if_none_match="*"), f("putObject", **o, key="new", body_base64=b64("")), f("getObject", **o, key="new"),
     *[f("putObject", **o, key=k, body_base64=b64(k)) for k in ("d/1", "d/2", "d/e/3", "odd/a b+c%20ü&=?#'(x).txt", "odd/two//slashes")], f("getObject", **o, key="odd/a b+c%20ü&=?#'(x).txt"), f("headObject", **o, key="odd/two//slashes"),
     f("listObjects", **o), f("listObjects", **o, prefix="d/", delimiter="/"), f("listObjects", **o, limit=2), lambda m, said: m.call(*f("listObjects", **o, limit=2, cursor=said.get("next_cursor") or "")), f("listObjects", **o, prefix="none"),
     f("copyObject", source_bucket=b, source_key="a.txt", **o, key="copy"), f("headObject", **o, key="copy"), f("copyObject", source_bucket=b, source_key="a.txt", bucket=other, key="over", content_type="x/y", metadata={"b": "2"}), f("headObject", bucket=other, key="over"), f("copyObject", source_bucket=b, source_key="a.txt", **o, key="copy", if_none_match="*"), f("copyObject", source_bucket=b, source_key="nobody", **o, key="x"),
     f("moveObject", **o, source_key="copy", key="moved"), f("headObject", **o, key="copy"), f("getObject", **o, key="moved"), f("moveObject", **o, source_key="nobody", key="x"),
     f("deleteObject", **o, key="moved"), f("deleteObject", **o, key="moved"), f("headObject", **o, key="moved"), f("deleteObjects", **o, keys=["d/1", "d/2", "nobody"]), f("listObjects", **o, prefix="d/"), f("getObject", **o, key="nobody"), f("putObject", **o, key="../x", body_base64=b64("x")), f("putObject", **o, key="", body_base64=""), f("putObject", **o, key="x", body_base64="%%"), f("multipartCapabilities", **o)]
def ways(b): return [signed(b, "up 1", "PUT", b"by url", content_type="text/plain"), f("getObject", bucket=b, key="up 1"), signed(b, "up 1", "GET"), signed(b, "up 1", "GET", response_content_disposition="attachment; filename=\"x.txt\"", response_content_type="a/b"), signed(b, "up 1", "PUT", b"again", content_type="text/plain", if_none_match="*"), signed(b, "none", "GET"), f("presignUrl", bucket=b, key="k", method="GET", expires_in_seconds=0), posted(b, "form", 10), f("headObject", bucket=b, key="form"), posted(b, "form2", 10, max_size_bytes=5)]
C = {
 "both": ["ide"], "iii": ["iii:http-client"], "before": stores, "after": configured, "ready": ["storage::listBuckets", {}], "apart": True,
 "vary": ["last_modified", "version_id", "expires_at", "upload_id", "created_at", "next_cursor", "raw_event_id", "endpoint_url", "latency_ms"],
 "cases": {
  **{f"objects on {b}": objects(b, o) for b, o in (("s3", "s3b"), ("gcs", "gcsb"), ("disk", "diskb"), ("r2", "s3b"))},
  **{f"signed ways to {b}": ways(b) for b in ("s3", "gcs", "disk")},
  **{f"parts on {b}": [parts(b, "big")] for b in ("s3", "r2", "gcs", "disk")},
  **{f"chunks to {b}": [relayed(b, "relay"), relayed(b, "small", 512), relayed(b, "relay", 256, if_none_match="*")] for b in ("s3", "gcs", "disk")},
  "versions": [f("putObject", bucket="kept", key="v", body_base64=b64("1")), f("putObject", bucket="kept", key="v", body_base64=b64("2")), f("deleteObject", bucket="kept", key="v"), f("getObject", bucket="kept", key="v"), f("moveObject", bucket="kept", source_key="v", key="w")],
  "what goes wrong": [f(n, bucket=b, key="k", **({"body_base64": ""} if n == "putObject" else {})) for b in ("wrong", "gone", "away", "sealed", "nobody") for n in ("getObject", "putObject")] + [f("testBucket", name=b) for b in ("s3", "gcs", "disk", "wrong", "gone", "away")],
  "buckets": [f("listBuckets"), f("getBucket", name="s3"), f("getBucket", name="gcs"), f("getBucket", name="none")],
 },
 "known": [*[{"original": a, "iii": b} for a in ("application/octet-stream", None) for b in ("text/plain", "a/b")],  # The stand-in for Google's store takes the type from a field that the Rust worker does not send there.
  {"original": "dispatch failure: io error: client error (Connect): tcp connect error: Connection refused (os error 111)", "iii": "no connection to 127.0.0.1:1: 127.0.0.1:1 can not be reached: Connection refused"},
  {"original": '{"code":"PROVIDER_ERROR","provider":"s3","inner_code":null,"message":"dispatch failure: io error: client error (Connect): tcp connect error: Connection refused (os error 111)"}',
   "iii": '{"code":"PROVIDER_ERROR","provider":"s3","inner_code":null,"message":"no connection to 127.0.0.1:1: 127.0.0.1:1 can not be reached: Connection refused"}'},
  {"original": '{"code":"INVALID_BASE64","reason":"Invalid symbol 37, offset 0."}', "iii": '{"code":"INVALID_BASE64","reason":"the body is not padded standard base64"}'}],
}
