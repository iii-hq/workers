import os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)) + "/../../../judge-base/iii/tests")
from judges import judge, openai
def gate(m): judge(m, "judge-openai::evaluate", "judge-openai", openai, "JUDGE_OPENAI_URL", "OPENAI_API_KEY")
