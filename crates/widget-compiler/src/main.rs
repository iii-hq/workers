//! The compiler by itself, as `cockpit __compile` is: one source from stdin, and
//! what came of it to stdout. For this crate's tests.

fn main() {
    iii_widget_compiler::child::serve()
}
