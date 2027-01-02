import os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)) + "/../../../provider-base/iii/tests")
from providers import *
def gate(m):
    provider(m, "github-copilot", "/chat/completions", "copilot/gpt-x", {"data": [{"id": "gpt-x", "name": "X", "capabilities": {"type": "chat", "supports": {"tool_calls": True}}}]})
    m.set("provider-github-copilot", env={"GITHUB_COPILOT_TOKEN": KEY})
