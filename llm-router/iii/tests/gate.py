import os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)) + "/../../../provider-base/iii/tests")
from providers import *
def gate(m):
    provider(m, "deepseek", "/chat/completions", "deepseek-flash"); m.beside("provider-deepseek")
    m.cuts_rust = "the Rust router knows no provider until each has registered again"
