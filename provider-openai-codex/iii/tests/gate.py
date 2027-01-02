import os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)) + "/../../../provider-base/iii/tests")
from providers import *
import base64
def gate(m):
    provider(m, "openai-codex", "/backend-api/codex/responses", "codex/gpt-x", {"models": [{"slug": "gpt-x", "display_name": "X", "visibility": "list", "priority": 1}]})
    says = {"exp": 4_000_000_000, "email": "ana@studio.example", "https://api.openai.com/auth": {"chatgpt_account_id": "acc-1", "chatgpt_plan_type": "pro"}}
    token = f"h.{base64.urlsafe_b64encode(json.dumps(says).encode()).decode().rstrip('=')}.{KEY}"
    credential = {"access_token": token, "refresh_token": "r", "id_token": None, "account_id": "acc-1", "expires_at": 4_000_000_000}
    kept = {"version": 1, "session": {"revision": "r1", "credential": credential, "needs_login": False, "signed_in_ms": 5}, "migration_complete": True}
    m.stand_in("secrets", {"secrets::resolve": {"value": json.dumps(kept)}, "secrets::compare-and-set": {"swapped": False}})
