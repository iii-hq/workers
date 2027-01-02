import os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)) + "/../../../agent-base/iii/tests")
from agents import *
def gate(m): agent(m, "claude", "--input-format", called="claude", config={"iii_context": False, "external_sessions": False, "terminal": {"auto_install": False, "setup_workspace": False}})
