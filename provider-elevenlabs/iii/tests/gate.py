import os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)) + "/../../../provider-base/iii/tests")
from providers import *
SOUND = b"\xff\xfb\x90\x00" + bytes(413)
def gate(m):
    def other(path, _): return (200, SOUND) if "/text-to-speech/" in path else (200, []) if path.endswith("/models") else None
    provider(m, "elevenlabs", "/v1", "eleven_multilingual_v2", other=other); m.asks = []; m.served = None
    m.ask("router::speak", {"provider": "elevenlabs", "text": "hi", "model": "eleven_multilingual_v2"}, lambda r: base64.b64decode(r["audio_base64"]) == SOUND)
    m.ready = lambda: (lambda r: isinstance(r, dict) and len(r.get("models", [])) > 0 or r)(m.call("router::models::list", provider="elevenlabs", modality="any"))
import base64
