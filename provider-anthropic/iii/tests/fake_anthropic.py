"""Anthropic, as a program on this machine: a second for an answer of twenty words."""
import json, socketserver, threading, time
class Anthropic(socketserver.StreamRequestHandler):
    begun = whole = 0; lock = threading.Lock()
    def say(self, e): b = f"event: {e['type']}\ndata: {json.dumps(e)}\n\n".encode(); self.wfile.write(b"%x\r\n" % len(b) + b + b"\r\n")
    def handle(self):
        while line := self.rfile.readline():
            length = 0
            while (h := self.rfile.readline().strip()): length = int(h.split(b":")[1]) if h.lower().startswith(b"content-length:") else length
            self.rfile.read(length)
            if line.startswith(b"GET"):
                b = b'{"data":[{"id":"claude-opus-5"}]}'; self.wfile.write(b"HTTP/1.1 200 OK\r\ncontent-length: %d\r\n\r\n" % len(b) + b); continue
            with self.lock: Anthropic.begun += 1
            try:
                self.wfile.write(b"HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n")
                self.say({"type": "message_start", "message": {"usage": {"input_tokens": 3}}}); self.say({"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": ""}})
                for i in range(20): self.say({"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": f"w{i} "}}); time.sleep(.05)
                self.say({"type": "content_block_stop", "index": 0}); self.say({"type": "message_delta", "delta": {"stop_reason": "end_turn"}, "usage": {"output_tokens": 20}}); self.say({"type": "message_stop"})
                with self.lock: Anthropic.whole += 1
                self.wfile.write(b"0\r\n\r\n")
            except OSError: return
class Server(socketserver.ThreadingTCPServer): daemon_threads = True; allow_reuse_address = True
def begin(at="127.0.0.1"):
    """Its port."""
    server = Server((at, 0), Anthropic); threading.Thread(target=server.serve_forever, daemon=True).start(); return server.server_address[1]
