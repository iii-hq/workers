"""With the real `pi` of `pi/node_modules`, and a model that this file plays."""
import http.server, json, os, sys, time
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)) + "/../../../agent-base/iii/tests")
from agents import *
class Model(http.server.BaseHTTPRequestHandler):
    """Says what it was told last. What ends with `slow` takes three seconds."""
    def do_POST(s):
        q = json.loads(s.rfile.read(int(s.headers["content-length"]))); said = q["messages"][-1]["content"]; said = said if isinstance(said, str) else "".join(b.get("text", "") for b in said)
        s.send_response(200); s.send_header("content-type", "text/event-stream"); s.end_headers()
        def say(delta, end=None, **more): s.wfile.write(f"data: {json.dumps({'id': 'c', 'object': 'chat.completion.chunk', 'created': 1, 'model': q['model'], 'choices': [{'index': 0, 'delta': delta, 'finish_reason': end}], **more})}\n\n".encode()); s.wfile.flush()
        try: say({"role": "assistant", "content": "you said "}); time.sleep(3 if said.endswith("slow") else 0); say({"content": said[-60:]}); say({}, "stop", usage={"prompt_tokens": 7, "completion_tokens": 3, "total_tokens": 10}); s.wfile.write(b"data: [DONE]\n\n")
        except OSError: pass
    def log_message(s, *a): pass
def gate(m):
    agent(m, "pi", "--mode", config={"defaults": {"model": "fake/m"}, "iii_context": False, "terminal": {"auto_install": False, "setup_workspace": False}}, real=f"{here}/../../../pi/node_modules/.bin/pi")
    at = m.root + "/home/.pi/agent"; os.makedirs(at); cost = {"input": 1, "output": 2, "cacheRead": 0, "cacheWrite": 0}
    json.dump({"providers": {"fake": {"baseUrl": f"http://{m.host}:{m.service(Model)}/v1", "api": "openai-completions", "apiKey": "k", "models": [{"id": "m", "name": "M", "reasoning": False, "input": ["text"], "contextWindow": 100000, "maxTokens": 1000, "cost": cost}]}}}, open(at + "/models.json", "w"))
