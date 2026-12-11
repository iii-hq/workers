//! Which safe-tier bodies keep their bytes, which of them are documents, and
//! the call to `document::to-markdown`.

const PDF: &[u8] = b"%PDF-";
const ZIP: &[u8] = b"PK\x03\x04";
const OLE: &[u8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";
const RTF: &[u8] = b"{\\rtf";
const GZIP: &[u8] = b"\x1F\x8B";

/// Spec rule 1: `%PDF-` begins the first 32 bytes once leading ASCII
/// whitespace and UTF-8 BOM bytes are skipped.
fn is_pdf(body: &[u8]) -> bool {
    let head = &body[..body.len().min(32)];
    let start = head
        .iter()
        .position(|b| !b.is_ascii_whitespace() && !matches!(b, 0xEF | 0xBB | 0xBF))
        .unwrap_or(head.len());
    head[start..].starts_with(PDF)
}

/// Whether the safe HTTP tier keeps this body's bytes in `PageData.raw`:
/// it starts with a PDF, ZIP, OLE, RTF or gzip signature (spec rule 1).
pub fn binary_signature(body: &[u8]) -> bool {
    is_pdf(body)
        || [ZIP, OLE, RTF, GZIP]
            .iter()
            .any(|sig| body.starts_with(sig))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_signature_matches_documents_and_gzip_only() {
        for body in [
            &b"%PDF-1.5\n"[..],
            b"\xEF\xBB\xBF%PDF-1.6",
            b"\r\n %PDF-1.3",
            b"PK\x03\x04zzzz",
            b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1\0",
            b"{\\rtf1\\ansi",
            b"\x1F\x8B\x08\0",
        ] {
            assert!(binary_signature(body), "{body:?}");
        }
        let mut padded = vec![b' '; 27];
        padded.extend_from_slice(b"%PDF-");
        assert!(binary_signature(&padded));
        padded.insert(0, b' ');
        assert!(!binary_signature(&padded));
        for body in [
            &b""[..],
            b"<html lang=\"en\"><body>",
            b"a note that cites %PDF- in prose",
            b"PK\x05\x06",
            b"\xD0\xCF\x11\xE0",
        ] {
            assert!(!binary_signature(body), "{body:?}");
        }
    }
}
