# The tests of the native UI

- `Aborted(Assertion failed: list_empty(&rt->gc_obj_list) …)` on stderr, once in some runs and with every test green, is the garbage collector of the QuickJS the tests run on (`quickjs-emscripten` 0.31.0) as a host closes.
- It is neither a test's nor the app's: the same messages played to that engine alone, with no test host, do it too. Whether it comes depends on how much was allocated before.
