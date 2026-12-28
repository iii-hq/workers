//! What a file is, by its bytes and its content type, never by its address.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Pdf,
    /// Word, PowerPoint, Excel, OpenDocument, RTF or EPUB. `document` finds out which.
    Document,
    /// Whatever `web` reads as well: images, plain text, JSON, unknown files.
    Other,
}

const ZIP: &[u8] = b"PK\x03\x04";
const OLE: &[u8] = b"\xD0\xCF\x11\xE0\xA1\xB1\x1A\xE1";

/// The names of the streams that make an OLE file a Word, PowerPoint or Excel file, or a locked newer one.
const OLE_STREAMS: [&str; 5] = [
    "WordDocument",
    "PowerPoint Document",
    "Workbook",
    "WORKBOOK",
    "EncryptedPackage",
];

/// How the first entry of an OpenDocument or EPUB file reads.
const ZIP_MIMETYPES: [&[u8]; 4] = [
    b"mimetypeapplication/epub+zip",
    b"mimetypeapplication/vnd.oasis.opendocument.text",
    b"mimetypeapplication/vnd.oasis.opendocument.spreadsheet",
    b"mimetypeapplication/vnd.oasis.opendocument.presentation",
];

/// Where a newer Word, Excel or PowerPoint file has its parts.
const OFFICE_FOLDERS: [&[u8]; 3] = [b"word/", b"xl/", b"ppt/"];

const OFFICE_TYPES: [&str; 7] = [
    "application/msword",
    "application/vnd.ms-word",
    "application/vnd.ms-excel",
    "application/vnd.ms-powerpoint",
    "application/vnd.openxmlformats-officedocument.",
    "application/vnd.oasis.opendocument.",
    "application/epub+zip",
];

/// How far into a file its PDF header may stand, as in `document`.
const PDF_HEADER_WITHIN: usize = 1024;

/// `content_type` is the bare media type in lower case.
pub fn of(bytes: &[u8], content_type: &str) -> Kind {
    let start = &bytes[..bytes.len().min(PDF_HEADER_WITHIN)];
    let words = start
        .strip_prefix(b"\xEF\xBB\xBF")
        .unwrap_or(start)
        .trim_ascii_start();
    // Text may speak of a PDF; other files may have a few bytes before the header.
    let is_text = words.starts_with(b"<")
        || content_type.starts_with("text/")
        || content_type.ends_with("json");
    if words.starts_with(b"%PDF-") || (!is_text && contains(start, b"%PDF-")) {
        return Kind::Pdf;
    }
    if bytes.starts_with(b"{\\rtf") {
        return Kind::Document;
    }
    if bytes.starts_with(ZIP) || bytes.starts_with(OLE) {
        let named = OFFICE_TYPES
            .iter()
            .any(|office| content_type.starts_with(office));
        return if named || is_office_zip(bytes) || is_office_ole(bytes) {
            Kind::Document
        } else {
            Kind::Other
        };
    }
    Kind::Other
}

/// An older Office file has the names that say so anywhere in it, so its start alone tells nothing.
pub fn is_ole(bytes: &[u8]) -> bool {
    bytes.starts_with(OLE)
}

/// The names of a ZIP file's entries stand in it as they are.
fn is_office_zip(bytes: &[u8]) -> bool {
    if !bytes.starts_with(ZIP) {
        return false;
    }
    let start = &bytes[..bytes.len().min(256)];
    ZIP_MIMETYPES.iter().any(|name| contains(start, name))
        || contains(bytes, b"[Content_Types].xml")
            && OFFICE_FOLDERS.iter().any(|folder| contains(bytes, folder))
}

/// The names of an OLE file's streams are written in UTF-16.
fn is_office_ole(bytes: &[u8]) -> bool {
    bytes.starts_with(OLE)
        && OLE_STREAMS.iter().any(|name| {
            let wide: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            contains(bytes, &wide)
        })
}

fn contains(bytes: &[u8], needle: &[u8]) -> bool {
    bytes.windows(needle.len()).any(|part| part == needle)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zip(names: &[&str]) -> Vec<u8> {
        let mut file = ZIP.to_vec();
        for name in names {
            file.extend_from_slice(&[0; 26]);
            file.extend_from_slice(name.as_bytes());
        }
        file
    }

    fn ole(stream: &str) -> Vec<u8> {
        let mut file = OLE.to_vec();
        file.extend([0; 600]);
        file.extend(stream.encode_utf16().flat_map(u16::to_le_bytes));
        file
    }

    #[test]
    fn r1_a_pdf_is_told_by_its_header() {
        assert_eq!(of(b"%PDF-1.7\n", "application/octet-stream"), Kind::Pdf);
        assert_eq!(of(b"\xEF\xBB\xBF\n%PDF-1.4", "text/html"), Kind::Pdf);
        assert_eq!(of(b"no pdf at all", "application/pdf"), Kind::Other);
    }

    #[test]
    fn r2_office_files_are_told_by_their_parts() {
        let any = "application/octet-stream";
        for names in [
            ["[Content_Types].xml", "word/document2.xml"],
            ["[Content_Types].xml", "xl/workbook.xml"],
            ["[Content_Types].xml", "ppt/presentation.xml"],
        ] {
            assert_eq!(of(&zip(&names), any), Kind::Document, "{names:?}");
        }
        assert_eq!(
            of(&zip(&["mimetypeapplication/epub+zip"]), any),
            Kind::Document
        );
        assert_eq!(
            of(
                &zip(&["mimetypeapplication/vnd.oasis.opendocument.text"]),
                any
            ),
            Kind::Document
        );
        for stream in ["WordDocument", "Workbook", "PowerPoint Document"] {
            assert_eq!(of(&ole(stream), any), Kind::Document, "{stream}");
        }
        assert_eq!(of(b"{\\rtf1 hello}", "text/plain"), Kind::Document);
    }

    #[test]
    fn r4_other_archives_and_files_are_passed() {
        let any = "application/zip";
        assert_eq!(
            of(&zip(&["src/main.rs", "word/list.txt"]), any),
            Kind::Other
        );
        assert_eq!(of(&ole("Property Set"), any), Kind::Other);
        assert_eq!(of(b"\x89PNG\r\n\x1a\n", "image/png"), Kind::Other);
        assert_eq!(of(b"{\"a\":1}", "application/json"), Kind::Other);
        assert_eq!(of(b"a,b\n1,2\n", "text/plain"), Kind::Other);
        assert_eq!(of(b"a,b\n1,2\n", "text/csv"), Kind::Other);
        assert_eq!(of(b"let magic = b\"%PDF-1.4\";", "text/plain"), Kind::Other);
        assert_eq!(
            of(b"{\"head\":\"%PDF-1.4\"}", "application/json"),
            Kind::Other
        );
    }

    #[test]
    fn r3_the_bytes_win_over_the_content_type() {
        let page = b"<!doctype html><p>see %PDF-1.7</p>";
        assert_eq!(of(page, "text/html"), Kind::Other);
        assert_eq!(of(page, "application/pdf"), Kind::Other);
        assert_eq!(of(page, "text/csv"), Kind::Other);
        // Cut before the names of its parts: the content type says it.
        let word = "application/vnd.openxmlformats-officedocument.wordprocessingml.document";
        assert_eq!(of(&zip(&["docProps/app.xml"]), word), Kind::Document);
    }
}
