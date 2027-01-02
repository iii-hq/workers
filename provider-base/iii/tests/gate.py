import os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)) + "/../../../provider-base/iii/tests")
from providers import *
def gate(m):
    provider(m, "deepseek", "/chat/completions", "deepseek-flash"); m.beside("provider-deepseek")
    def before():
        """Only the worker that registered a provider has its requests sent, and nothing that would do for it lies in `state`."""
        own = {"url": "http://elsewhere.test/chat/completions", "key": ""}
        assert m.call("provider-base::join", provider={"id": "deepseek", "display_name": "x", "defaults": {"api_url": own["url"]}, "worker_id": "x", "icon_svg": ""}) == {"ok": True}
        for f, more in {"provider-base::send": {"route": "models"}, "provider-base::place_of": {}, "provider-base::live": {"route": "models", "id": "x"}}.items():
            r = m.call(f, provider="deepseek", own=own, **more); assert "router/registration_rejected" in str(r), (f, r)
        for more in [{}, {"for_worker": "x"}, {"token": "x"}]:
            r = m.call("router::provider::resolve", id="deepseek", **more); assert "router/registration_rejected" in str(r), r
        assert not m.call("state::get", scope="provider-deepseek", key="registration_token")
        assert "elsewhere" not in str(m.call("router::provider::list"))
    m.before = before
