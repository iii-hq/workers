import os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)) + "/../../../agent-base/iii/tests")
from agents import *
def gate(m): agent(m, "cursor-agent", None, {"cwd": "/tmp", "model": "auto"}, config={"local_backend": "cli-acp"})
