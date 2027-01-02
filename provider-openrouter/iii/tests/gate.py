import os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)) + "/../../../provider-base/iii/tests")
from providers import *
def gate(m): provider(m, "openrouter", "/api/v1/chat/completions", "openrouter/a/b", {"data": [{"id": "a/b", "name": "B", "context_length": 200000, "supported_parameters": ["tools"], "architecture": {"output_modalities": ["text"]}}]})
