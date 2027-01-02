import os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)) + "/../../../judge-base/iii/tests")
from judges import typesafe
def gate(m): typesafe(m, "judge-typesafe::evaluate")
