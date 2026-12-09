// Reads the documents a user imports into plain text, on the device and
// with no model, along with what fact extraction needs besides the words:
// each line's font size, for guessing the user's name, and the links, whose
// addresses often appear nowhere in the text.

pub mod markdown;
pub mod name;
pub mod pdf;

use std::ops::Range;
use std::path::Path;

/// The font size given to lines of text that has none, in points: a
/// browser's default of 16px (CSS's 96px to 72pt).
const BODY_SIZE: f32 = 12.;
/// Lines whose font sizes differ by less than this, in points, are set in
/// the same size: a heading is bigger by more.
const SIZE_TOLERANCE: f32 = 0.5;
/// A line broken off where it ran out of room has at least this many words:
/// fewer, and it ended where its writer did, as a heading or a list item.
const FULL_LINE_WORDS: usize = 4;

/// A document read into text.
#[derive(Debug, Default)]
pub struct Reading {
    /// As read; the spans below are byte offsets into it. `document_texts.text`
    /// stores it as the user corrected it, a PDF's after `rejoin`.
    pub text: String,
    /// In reading order.
    pub lines: Vec<TextLine>,
    pub links: Vec<Link>,
    /// What may be missing or wrong in the text, for the user to check.
    pub warnings: Vec<Warning>,
}

#[derive(Debug, PartialEq)]
pub struct TextLine {
    pub span: Range<usize>,
    /// Counted from 0.
    pub page: usize,
    /// Its largest font size, in points.
    pub size: f32,
}

#[derive(Debug, PartialEq)]
pub struct Link {
    pub address: String,
    /// The text it covers; none when it covers only an icon.
    pub span: Option<Range<usize>>,
    /// The line it sits on, as an index into `lines`.
    pub line: Option<usize>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Warning {
    /// The page has pictures but no text, like a scanned page, so none of
    /// its words were read.
    NoText { page: usize },
    /// The page uses a font drawn as pictures (Type 3) with letters that
    /// don't say what they are, so some of its words are missing.
    DrawnFont { page: usize },
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    /// Needs a password to open.
    Encrypted,
    /// Not a document of its kind, or too damaged to read.
    Invalid,
    /// Has no text to read, like a scan.
    NoText,
    /// A text file with nothing in it.
    Empty,
    /// A text file not in UTF-8 or UTF-16, or not text at all.
    Encoding,
    /// A kind of file that can't be read.
    Unsupported,
}

/// What a file is, to know how to read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Pdf,
    Markdown,
    Text,
}

impl Format {
    /// A PDF by its header, whatever the file's name; other files by their
    /// extension, since any file can look like text.
    pub fn of(file_name: &str, bytes: &[u8]) -> Result<Self, Error> {
        // PDF readers look for the header within the first 1024 bytes
        // (PDF 2.0, annex H).
        let header = &bytes[..bytes.len().min(1024)];
        if header.windows(5).any(|window| window == b"%PDF-") {
            return Ok(Self::Pdf);
        }
        let extension = Path::new(file_name)
            .extension()
            .map(|extension| extension.to_string_lossy().to_lowercase());
        match extension.as_deref() {
            Some("pdf") => Ok(Self::Pdf),
            Some("md" | "markdown") => Ok(Self::Markdown),
            None | Some("txt" | "text") => Ok(Self::Text),
            Some(_) => Err(Error::Unsupported),
        }
    }

    /// What `files.media_type` stores.
    pub fn media_type(self) -> &'static str {
        match self {
            Self::Pdf => "application/pdf",
            // RFC 7763.
            Self::Markdown => "text/markdown",
            Self::Text => "text/plain",
        }
    }
}

/// The text of the file in `bytes`.
pub fn read(format: Format, bytes: Vec<u8>) -> Result<Reading, Error> {
    match format {
        Format::Pdf => pdf::read(bytes),
        Format::Markdown => markdown::read(&decode(&bytes)?),
        Format::Text => {
            let text = decode(&bytes)?.replace("\r\n", "\n");
            let mut lines = Vec::new();
            let mut start = 0;
            for line in text.split_inclusive('\n') {
                let content = line.trim_end();
                if !content.is_empty() {
                    lines.push(TextLine {
                        span: start..start + content.len(),
                        page: 0,
                        size: BODY_SIZE,
                    });
                }
                start += line.len();
            }
            Ok(Reading {
                text,
                lines,
                ..Reading::default()
            })
        }
    }
}

/// The reading's text with a sentence a PDF's layout broke across lines put
/// back on one: a line that doesn't end a sentence or lead into a list (`.`,
/// `:`, `;`, `?`, `!`) is joined to the next when that starts in lowercase.
/// Not where the page or the font size changes, as under a heading, nor
/// after a line too short to have run out of room ("Skills", "Tools: Git"),
/// nor onto a name with a capital inside ("iOS", "eBay"), nor where either
/// side has an address, as a contact line's email or link.
pub fn rejoin(reading: &Reading) -> String {
    let text = reading.text.as_str();
    // Compounds are looked for in it, once for each hyphen a line ends on.
    let lowercase = text.to_lowercase();
    let mut joined = String::with_capacity(text.len());
    let mut start = 0;
    let mut previous_line: Option<&TextLine> = None;
    for (index, line) in text.split('\n').enumerate() {
        let this_line = reading
            .lines
            .binary_search_by_key(&start, |line| line.span.start)
            .ok()
            .and_then(|found| reading.lines.get(found));
        start += line.len() + 1;
        if index > 0 {
            let previous = joined.rsplit('\n').next().unwrap_or_default();
            let same_style = match (previous_line, this_line) {
                (Some(above), Some(below)) => {
                    above.page == below.page && (above.size - below.size).abs() < SIZE_TOLERANCE
                }
                _ => true,
            };
            if same_style && continues(previous, line) {
                let next = line.trim_start();
                let end = previous.trim_end();
                // A dash on its own ("2020 -") isn't a word broken in two.
                let split_word = end
                    .strip_suffix('-')
                    .and_then(|before| before.chars().next_back())
                    .is_some_and(char::is_alphanumeric);
                let hyphenated = split_word && !is_compound(&lowercase, end, next);
                joined.truncate(joined.trim_end().len());
                if hyphenated {
                    joined.pop();
                } else if !split_word {
                    joined.push(' ');
                }
                joined.push_str(next);
                previous_line = this_line.or(previous_line);
                continue;
            }
            joined.push('\n');
        }
        joined.push_str(line);
        if this_line.is_some() {
            previous_line = this_line;
        }
    }
    joined
}

/// Whether the word `line` ends on a hyphen and `next` finishes is a
/// compound, as "real-time", and not one a layout hyphenated, as
/// "administra-tion": it goes on with another hyphen ("easy-to-read"), or
/// the text, given in lowercase, has it whole, hyphen and all, elsewhere.
fn is_compound(lowercase: &str, line: &str, next: &str) -> bool {
    let start = line.split_whitespace().next_back().unwrap_or_default();
    let end = next
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .trim_end_matches(|character: char| !character.is_alphanumeric());
    end.contains('-') || lowercase.contains(&format!("{start}{end}").to_lowercase())
}

/// Whether `next` carries on the sentence `line` broke off.
fn continues(line: &str, next: &str) -> bool {
    let is_address = |word: &str| word.contains(['@', '/']) || word.starts_with("www.");
    let end = line.trim_end();
    let start = next.trim_start();
    let first = start.split_whitespace().next().unwrap_or_default();
    end.split_whitespace().count() >= FULL_LINE_WORDS
        && !end.ends_with(['.', ':', ';', '?', '!'])
        && start.chars().next().is_some_and(char::is_lowercase)
        && !first.chars().any(char::is_uppercase)
        && !end.split_whitespace().next_back().is_some_and(is_address)
        && !start.split_whitespace().any(is_address)
}

/// Text in UTF-8, or in UTF-16 with a byte order mark, as Windows' Notepad
/// once saved it.
fn decode(bytes: &[u8]) -> Result<String, Error> {
    let utf16 = |bytes: &[u8], unit: fn([u8; 2]) -> u16| {
        let units = bytes.chunks_exact(2).map(|pair| unit([pair[0], pair[1]]));
        char::decode_utf16(units)
            .collect::<Result<String, _>>()
            .map_err(|_| Error::Encoding)
    };
    let text = match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => {
            String::from_utf8(rest.to_vec()).map_err(|_| Error::Encoding)?
        }
        [0xFF, 0xFE, rest @ ..] => utf16(rest, u16::from_le_bytes)?,
        [0xFE, 0xFF, rest @ ..] => utf16(rest, u16::from_be_bytes)?,
        _ => String::from_utf8(bytes.to_vec()).map_err(|_| Error::Encoding)?,
    };
    // Text files don't hold NUL; a file that does is something else named
    // as text.
    if text.contains('\0') {
        return Err(Error::Encoding);
    }
    if text.trim().is_empty() {
        return Err(Error::Empty);
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pdf_is_known_by_its_header_and_others_by_their_extension() {
        assert_eq!(Format::of("cv.txt", b"%PDF-1.7\n"), Ok(Format::Pdf));
        assert_eq!(Format::of("cv.PDF", b"damaged"), Ok(Format::Pdf));
        assert_eq!(Format::of("cv.Markdown", b"# Alex"), Ok(Format::Markdown));
        assert_eq!(Format::of("cv.txt", b"Alex"), Ok(Format::Text));
        assert_eq!(Format::of("CV", b"Alex"), Ok(Format::Text));
        assert_eq!(
            Format::of("cv.docx", b"PK\x03\x04"),
            Err(Error::Unsupported)
        );
    }

    /// `text` read as a text file is: every line one size, on one page.
    fn rejoined(text: &str) -> String {
        match read(Format::Text, text.as_bytes().to_vec()) {
            Ok(reading) => rejoin(&reading),
            Err(error) => panic!("{text:?} doesn't read: {error:?}"),
        }
    }

    #[test]
    fn a_sentence_broken_across_lines_is_put_back_on_one() {
        assert_eq!(
            rejoined(
                "Led the migration of 12 services\nfrom Python to Rust, cutting\n  latency by 40%.\nMentored four engineers."
            ),
            "Led the migration of 12 services from Python to Rust, cutting latency by 40%.\n\
             Mentored four engineers."
        );
        assert_eq!(
            rejoined("Answers questions in English and Bengali by retrieval and gener-\nation."),
            "Answers questions in English and Bengali by retrieval and generation.",
            "a word the layout hyphenated is whole again"
        );
        assert_eq!(
            rejoined("Built a real-time chat.\nBuilt the dashboards in real-\ntime with them."),
            "Built a real-time chat.\nBuilt the dashboards in real-time with them.",
            "a compound the text has elsewhere keeps its hyphen"
        );
        assert_eq!(
            rejoined("Worked on site in Dhaka from Jan 2020 -\npresent day with the team."),
            "Worked on site in Dhaka from Jan 2020 - present day with the team.",
            "a dash on its own is kept, apart"
        );
    }

    #[test]
    fn a_line_that_ends_or_starts_something_stays_its_own() {
        for text in [
            "Skills used on the job:\nrust, go",
            "Shipped it to production.\nthen moved on",
            "Experience\n\nled the team",
            "Experience\nSenior Engineer",
            "Built the API for the team\n• cut latency",
            "Alex Rahman\nalex@example.com",
            "alex@example.com\ngithub.com/alex",
            "Portfolio: alexr.dev/work\nwww.alexr.dev",
            "Skills\niOS, Swift",
            "Tools: Git\nnpm, yarn",
            "Built a marketplace for second hand books\neBay clone in React",
            "Trained a model for legal question answering\nkaggle link : https://kaggle.com/code/x",
        ] {
            assert_eq!(rejoined(text), text);
        }
    }

    #[test]
    fn a_heading_set_bigger_or_a_new_page_stays_apart() {
        let text = "Built the ingest pipeline for the routing team\nprojects and talks given abroad\nmore of it";
        let line = |span: Range<usize>, page: usize, size: f32| TextLine { span, page, size };
        let reading = Reading {
            text: text.to_owned(),
            lines: vec![
                line(0..46, 0, 11.),
                line(47..78, 0, 16.),
                line(79..89, 1, 16.),
            ],
            ..Reading::default()
        };
        assert_eq!(rejoin(&reading), text);
    }

    #[test]
    fn text_is_read_as_it_is_with_one_line_per_line() {
        let reading =
            read(Format::Text, b"Alex Rahman\r\n\r\nRust  \r\n".to_vec()).expect("text that reads");
        assert_eq!(reading.text, "Alex Rahman\n\nRust  \n");
        let lines: Vec<_> = reading
            .lines
            .iter()
            .map(|line| &reading.text[line.span.clone()])
            .collect();
        assert_eq!(lines, ["Alex Rahman", "Rust"]);
    }

    #[test]
    fn text_in_utf16_with_a_byte_order_mark_is_read() {
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend("Zoë".encode_utf16().flat_map(u16::to_le_bytes));
        let reading = read(Format::Text, bytes).expect("UTF-16 that reads");
        assert_eq!(reading.text, "Zoë");
    }

    #[test]
    fn text_that_isnt_text_or_is_empty_says_so() {
        assert_eq!(
            read(Format::Text, vec![0xC3, 0x28]).map(|_| ()),
            Err(Error::Encoding),
            "not UTF-8"
        );
        assert_eq!(
            read(Format::Text, b"PK\x03\x04\0\0".to_vec()).map(|_| ()),
            Err(Error::Encoding),
            "binary"
        );
        assert_eq!(
            read(Format::Text, b"\xEF\xBB\xBF \n".to_vec()).map(|_| ()),
            Err(Error::Empty)
        );
    }
}
