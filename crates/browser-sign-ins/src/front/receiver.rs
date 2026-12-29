//! Who gets the sign-ins: the address the person types, the code they paste,
//! and the computer's name they type to say yes.

use std::io;

use super::{Terminal, answer, words};
use crate::{Address, Code, Host, unix_now, was_used};

/// Asks until there is an address, and shows it. `None` when the person stops.
pub(super) fn ask_address(terminal: &mut dyn Terminal, host: &Host) -> io::Result<Option<Address>> {
    terminal.say(words::ASK_ADDRESS)?;
    loop {
        let Some(typed) = answer(terminal, "Address (q stops): ")? else {
            return Ok(None);
        };
        match Address::parse(&typed) {
            Ok(address) => {
                terminal.say(&words::large(&address, was_used(host, &address)))?;
                return Ok(Some(address));
            }
            Err(error) => terminal.say(&error.to_string())?,
        }
    }
}

/// Asks until there is a code that was made at `address`, and shows what it says
/// it is for.
pub(super) fn ask_code(terminal: &mut dyn Terminal, address: &Address) -> io::Result<Option<Code>> {
    terminal.say(words::ASK_CODE)?;
    loop {
        let Some(pasted) = answer(terminal, "Code (q stops): ")? else {
            return Ok(None);
        };
        let checked = Code::parse(&pasted).and_then(|code| {
            code.check(address, unix_now())?;
            Ok(code)
        });
        match checked {
            Ok(code) => {
                terminal.say(&words::code_is_for(code.purpose()))?;
                return Ok(Some(code));
            }
            Err(error) => terminal.say(&error.to_string())?,
        }
    }
}

/// The yes: whose computer it is, so that nobody agrees without having read where
/// it goes. Anything else asks again, and nothing goes on by itself.
pub(super) fn confirm(terminal: &mut dyn Terminal, address: &Address) -> io::Result<bool> {
    loop {
        let question = "To go on, type whose computer that is, or its whole name (q stops): ";
        let Some(typed) = answer(terminal, question)? else {
            return Ok(false);
        };
        if address.is_called(&typed) {
            return Ok(true);
        }
        let hint = match address.belongs_to() {
            Some(owner) => {
                format!("It belongs to {owner}: type that, or all of it before its ending.")
            }
            None => format!("Type its whole name: {}", address.host()),
        };
        terminal.say(&format!("That isn't it. {hint}"))?;
    }
}
