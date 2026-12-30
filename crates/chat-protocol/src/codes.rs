//! The codes people read, compare and keep.

use crate::keys::{Machine, MachineKeys};
use crate::{ChatError, Res, hash, random};

/// Crockford's base32: no I, L, O, U.
const LETTERS: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";
/// Makes trying keys until one gives the same short code far too slow.
const ROUNDS: u32 = 120_000;

fn slow(label: &str, input: &[&[u8]]) -> [u8; 32] {
    let mut out = [0u8; 32];
    pbkdf2::pbkdf2_hmac::<sha2::Sha256>(hash(input).as_bytes(), label.as_bytes(), ROUNDS, &mut out);
    out
}

fn letters(bytes: &[u8], count: usize) -> String {
    let (mut buffer, mut bits, mut out) = (0u32, 0u32, String::new());
    for byte in bytes {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 && out.len() < count {
            bits -= 5;
            out.push(LETTERS[((buffer >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 && out.len() < count {
        out.push(LETTERS[((buffer << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn grouped(text: &str, size: usize) -> String {
    text.as_bytes()
        .chunks(size)
        .map(|chunk| std::str::from_utf8(chunk).expect("ascii"))
        .collect::<Vec<_>>()
        .join("-")
}

/// What a new machine shows and an older one shows too, before it is let in: `K7QM-2XHD`. The same only when both see
/// the same chain (`genesis`) and the same new machine.
pub fn pairing(genesis: &str, machine: &Machine) -> String {
    let bytes = slow(
        "chat/pairing/v1",
        &[
            genesis.as_bytes(),
            machine.sign_key.as_bytes(),
            machine.seal_key.as_bytes(),
        ],
    );
    grouped(&letters(&bytes, 8), 4)
}

/// What two people compare: the same numbers on both sides when nobody is in between.
pub fn safety(a: (&str, &str), b: (&str, &str)) -> String {
    let (first, second) = if a <= b { (a, b) } else { (b, a) };
    let bytes = slow(
        "chat/safety/v1",
        &[
            first.0.as_bytes(),
            first.1.as_bytes(),
            second.0.as_bytes(),
            second.1.as_bytes(),
        ],
    );
    bytes
        .chunks(5)
        .take(6)
        .map(|chunk| {
            let number = chunk.iter().fold(0u64, |n, b| (n << 8) | u64::from(*b));
            format!("{:05}", number % 100_000)
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// A new recovery code: 128 random bits and a check, `XXXX-…` in seven groups.
pub fn recovery() -> String {
    recovery_text(&random::<16>())
}

fn recovery_text(secret: &[u8; 16]) -> String {
    let check = hash(&[b"chat/recovery-check/v1", secret]);
    let mut text = letters(secret, 26);
    text.push_str(&letters(check.as_bytes(), 2));
    grouped(&text, 4)
}

/// The machine a recovery code is. Case, spaces and dashes do not matter, nor `O` for `0`.
pub fn recovery_keys(code: &str) -> Res<MachineKeys> {
    let wrong = || {
        ChatError::new(
            "WRONG_CODE",
            "This is not a recovery code. Check it: it has 28 letters and numbers.",
        )
    };
    let (mut bytes, mut buffer, mut bits) = (Vec::new(), 0u32, 0u32);
    let mut count = 0;
    for c in code.chars().filter(|c| !c.is_whitespace() && *c != '-') {
        let c = match c.to_ascii_uppercase() {
            'O' => '0',
            'I' | 'L' => '1',
            c => c,
        };
        let value = LETTERS
            .iter()
            .position(|l| *l as char == c)
            .ok_or_else(wrong)? as u32;
        count += 1;
        if count <= 26 {
            buffer = (buffer << 5) | value;
            bits += 5;
            if bits >= 8 {
                bits -= 8;
                bytes.push(((buffer >> bits) & 255) as u8);
            }
        }
    }
    let secret: [u8; 16] = bytes.try_into().map_err(|_| wrong())?;
    let plain = |text: &str| -> String {
        text.chars()
            .filter(|c| !c.is_whitespace() && *c != '-')
            .map(|c| match c.to_ascii_uppercase() {
                'O' => '0',
                'I' | 'L' => '1',
                c => c,
            })
            .collect()
    };
    if plain(&recovery_text(&secret)) != plain(code) {
        return Err(wrong());
    }
    let mut seed = [0u8; 32];
    hkdf::Hkdf::<sha2::Sha256>::new(Some(b"chat/recovery/v1"), &secret)
        .expand(b"machine", &mut seed)
        .expect("32 bytes is a valid length");
    Ok(MachineKeys::from_seed(seed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::MachineKind;

    #[test]
    fn a_recovery_code_is_the_same_machine_however_it_is_typed() {
        let code = recovery();
        assert_eq!(code.len(), 28 + 6, "{code}");
        let id = recovery_keys(&code).unwrap().id();
        let typed = code
            .to_lowercase()
            .replace('-', " ")
            .replace('0', "o")
            .replace('1', "l");
        assert_eq!(recovery_keys(&typed).unwrap().id(), id);
    }

    #[test]
    fn a_wrong_letter_is_noticed() {
        let code = recovery();
        let last = if code.ends_with('7') { "8" } else { "7" };
        let wrong = format!("{}{last}", &code[..code.len() - 1]);
        assert_eq!(recovery_keys(&wrong).unwrap_err().code, "WRONG_CODE");
        assert_eq!(recovery_keys("hello").unwrap_err().code, "WRONG_CODE");
        assert_eq!(recovery_keys(&code[..20]).unwrap_err().code, "WRONG_CODE");
    }

    #[test]
    fn both_sides_see_the_same_codes() {
        let machine = MachineKeys::generate().machine("Air", MachineKind::Machine);
        let code = pairing("p1", &machine);
        assert_eq!(code.len(), 9);
        assert_eq!(code, pairing("p1", &machine));
        assert_ne!(code, pairing("p2", &machine));
        assert_eq!(
            safety(("a", "1"), ("b", "2")),
            safety(("b", "2"), ("a", "1"))
        );
        assert_ne!(
            safety(("a", "1"), ("b", "2")),
            safety(("a", "1"), ("b", "3"))
        );
        assert_eq!(safety(("a", "1"), ("b", "2")).len(), 35);
    }
}
