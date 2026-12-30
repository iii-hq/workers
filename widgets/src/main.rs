//! `widgets __compile`: the compiler of one source.

use iii_widgets::compiler::child;

fn main() {
    if std::env::args().nth(1).as_deref() == Some(child::ARGUMENT) {
        child::serve()
    }
}
