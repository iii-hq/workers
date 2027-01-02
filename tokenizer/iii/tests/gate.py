def gate(m):
    m.ask("tokenizer::count", {"texts": ["hello world", "", "a" * 64], "vocabulary": "o200k"}, lambda r: r[:2] == [2, 0] and r[2] == 8)
