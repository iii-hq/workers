//! From the cookies in memory to the person's word that they arrived where they
//! should.

use std::io;

use super::{Ended, Terminal, answer, words};
use crate::{Address, Code, Destination, Host, PutError, SiteCookies};

pub(super) async fn send<D: Destination>(
    terminal: &mut dyn Terminal,
    host: &Host,
    address: &Address,
    code: &Code,
    destination: &D,
    mut read: Vec<SiteCookies>,
) -> io::Result<Ended> {
    let sealed = match crate::seal(code, &mut read) {
        Ok(sealed) => sealed,
        Err(error) => {
            terminal.say(&format!("{error} Nothing was copied."))?;
            return Ok(Ended::Failed);
        }
    };
    let any = read.iter().any(|site| !site.cookies.is_empty());
    let told: Vec<String> = read.iter().map(|site| words::outcome(site, any)).collect();
    let sites: Vec<String> = read
        .iter()
        .filter(|site| !site.cookies.is_empty())
        .map(|site| words::shown(&site.site))
        .collect();
    // From here on only the receiver can read them.
    drop(read);
    if !any {
        terminal.say(&told.join("\n"))?;
        terminal.say("There is nothing to copy.")?;
        return Ok(Ended::Stopped);
    }

    let kind = code.purpose().receiver;
    match destination.put(address, kind, sealed.package).await {
        // Only what somebody there says. Nothing is said to have worked before the
        // person has seen the words on the page, which only the right receiver
        // can show.
        Ok(()) => {}
        Err(error) if error.is_before_sending() => {
            terminal.say(&format!("{error} Nothing was copied."))?;
            return Ok(Ended::Failed);
        }
        // It may have arrived all the same.
        Err(PutError::BrokenOff) => {
            terminal.say(&PutError::BrokenOff.to_string())?;
            terminal.say(&words::compare(sealed.words))?;
            terminal.say(&words::if_not_the_same(&sites))?;
            return Ok(Ended::Doubtful);
        }
        // The package was there, and a refusal is only what the other side says.
        Err(error) => {
            terminal.say(&error.to_string())?;
            terminal.say(&words::maybe_read(sealed.words))?;
            terminal.say(&words::sign_out(&sites))?;
            return Ok(Ended::Doubtful);
        }
    }

    terminal.say("")?;
    terminal.say(&told.join("\n"))?;
    terminal.say(&words::compare(sealed.words))?;
    loop {
        let said = answer(
            terminal,
            "Does it show the same four? Without any words, say no. (yes/no) ",
        )?;
        match said.as_deref().map(str::to_ascii_lowercase).as_deref() {
            Some("yes") => {
                terminal.say("Then choose \"Load\" there. Nothing is loaded before.")?;
                // Not remembered, it is shown as new the next time. That is all.
                let _ = crate::remember(host, address);
                return Ok(Ended::Sent);
            }
            Some("no") => {
                terminal.say(&words::sign_out(&sites))?;
                return Ok(Ended::Doubtful);
            }
            Some(_) => terminal.say("Type yes or no.")?,
            None => {
                terminal.say(&words::if_not_the_same(&sites))?;
                return Ok(Ended::Doubtful);
            }
        }
    }
}
