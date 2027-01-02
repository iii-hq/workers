#!/usr/bin/env python3
"""The bytes, limits and addresses of `http-client::fetch`, on a service of this test. III_ENGINE_BIN, and III_BINS for the shared code."""
import base64, http.server, json, os, sys, threading
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)) + "/../../../scripts/beside")
from mesh import *
B=bytes(range(256))*20
class H(http.server.BaseHTTPRequestHandler):
    protocol_version='HTTP/1.1'
    def log_message(s,*a): pass
    def do(s):
        n=int(s.headers.get('content-length',0)); b=s.rfile.read(n)
        if 'broken' in s.path:
            s.send_response(200); s.send_header('content-length','9000'); s.end_headers(); s.wfile.write(B); s.wfile.flush(); s.connection.shutdown(2); return
        out=json.dumps({'m':s.command,'p':s.path,'a':s.headers.get('authorization'),'n':n,'b':b.hex()[:40]}).encode() if 'echo' in s.path else B
        s.send_response(200); s.send_header('content-length',str(len(out))); s.end_headers()
        if s.command!='HEAD': s.wfile.write(out)
    do_GET=do_POST=do_HEAD=do
f=http.server.ThreadingHTTPServer(('127.0.0.1',0),H); threading.Thread(target=f.serve_forever,daemon=True).start(); U=f'http://127.0.0.1:{f.server_port}'
bad = []; m=Mesh('iii')
try:
    m.in_iii('http-client'); m.wait_for('http-client','http-client::cancel',{'id':'x'})
    def go(**a):
        r=m.call('http-client::fetch',a)
        if 'body' in r: b=base64.b64decode(r['body']); r['body']=b.decode() if b[:1]==b'{' else (len(b), b==B[:len(b)])
        r.pop('headers',0); return json.loads(reason_code(r['erred'])) if 'erred' in r else [r['status'], r['body'], r['whole']]
    def reason_code(e): return json.dumps(json.loads(e.removeprefix("Error: "))["code"])
    def same(a, b): print("ok  " if a == b else "BAD ", b if a == b else (a, b)); bad.append(a != b)
    same(go(url=U+'/x'), [200, (5120, True), True])
    same(go(url=U+'/x', most_bytes=100), [200, (100, True), False])
    same(go(url=U+'/x', method='HEAD'), [200, (0, True), True])
    same(go(url=U+'/broken'), [200, (5120, True), False])
    said = json.loads(go(url=U.replace('//', '//me:s%40c@')+'/echo?q=1#f', method='POST', body=base64.b64encode(B).decode())[1])
    same([said[k] for k in 'mpan'], ['POST', '/echo?q=1', 'Basic ' + base64.b64encode(b'me:s@c').decode(), 5120])
    same(go(url=U+'/x', only=['everybody']), 'http-client/kept'); same(go(url=U.replace('127.0.0.1', 'localhost')+'/x', only=['private'], direct=True), 'http-client/kept')
    same(go(url=U+'/x', only=['this_machine']), [200, (5120, True), True]); same(go(url='ftp://x/'), 'http-client/invalid_url')
    same('erred' in m.call('http-client::request', {'url': U+'/broken'}), True)
finally: m.end()
sys.exit(any(bad))
