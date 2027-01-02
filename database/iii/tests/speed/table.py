# The numbers of several runs side by side: python3 table.py <file>..   (the middle one, in ms, or how many a second)
import sys, pathlib
runs = [(pathlib.Path(f).name, dict((l.split("\t")[0], l.split("\t")[1].strip()) for l in open(f) if "\t" in l)) for f in sys.argv[1:]]
names = list(dict.fromkeys(k for _, r in runs for k in r))
print("".ljust(24), *(n.rjust(14) for n, _ in runs))
for k in names: print(k.ljust(24), *(r.get(k, "-").rjust(14) for _, r in runs))
