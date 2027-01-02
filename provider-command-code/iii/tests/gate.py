import os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)) + "/../../../provider-base/iii/tests")
from providers import *
def gate(m): provider(m, "command-code", "/provider/v1", "command-code/gpt-x", {"data": [{"id": "gpt-x", "name": "X", "context_length": 200000}]})
