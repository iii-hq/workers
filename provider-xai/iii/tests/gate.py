import os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)) + "/../../../provider-base/iii/tests")
from providers import *
def gate(m): provider(m, "xai", "/v1/chat/completions", "grok-4.3")
