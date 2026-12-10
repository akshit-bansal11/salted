//! Notes: free text kept in the vault body beside the entries, sealed,
//! backed up and restored the same way.

use std::fmt;

use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, ZeroizeOnDrop, Zeroizing};

use crate::{Error, Result, crypto};

/// Unicode code points, counted after trimming.
pub const MAX_TITLE_CHARS: usize = 200;
/// UTF-8 bytes. Also the most an imported file may hold.
pub const MAX_TEXT_BYTES: usize = 1024 * 1024;

#[derive(Clone, Serialize, Deserialize, Zeroize, ZeroizeOnDrop)]
#[serde(deny_unknown_fields)]
pub struct Note {
    /// 32 lowercase hex digits from the OS RNG.
    pub id: String,
    pub title: String,
    pub text: String,
    /// Unix seconds.
    pub created: u64,
    /// Unix seconds of the last change. Every save moves it forward by at
    /// least one, so two saves never share it and a conflict always shows.
    pub updated: u64,
}

/// Never prints the text, so a note can be debug-printed safely.
impl fmt::Debug for Note {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Note")
            .field("id", &self.id)
            .field("title", &self.title)
            .field("text", &"<redacted>")
            .field("created", &self.created)
            .field("updated", &self.updated)
            .finish()
    }
}

/// A note as the list shows it: never its text.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct NoteInfo {
    pub id: String,
    pub title: String,
    pub updated: u64,
    /// UTF-8 length of the text.
    pub bytes: usize,
}

/// The title as it is stored: trimmed, 1 to 200 code points, no control
/// characters (Unicode Cc).
pub(crate) fn check_title(title: &str) -> Result<&str> {
    let title = title.trim();
    if title.is_empty() {
        return Err(Error::InvalidName("A note needs a title.".into()));
    }
    if title.chars().count() > MAX_TITLE_CHARS {
        return Err(Error::InvalidName(format!(
            "A note title can be at most {MAX_TITLE_CHARS} characters. Shorten it."
        )));
    }
    if title.chars().any(char::is_control) {
        return Err(Error::InvalidName(
            "A note title cannot hold tabs, line breaks or other control characters.".into(),
        ));
    }
    Ok(title)
}

pub(crate) fn check_text(text: &str) -> Result<()> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(Error::TooLarge(
            "A note can hold at most 1 MiB of text. Split it into two notes.".into(),
        ));
    }
    Ok(())
}

pub(crate) fn new_id() -> String {
    crate::release::to_hex(&crypto::random::<16>())
}

fn most_recent_first(notes: &[Note]) -> Vec<&Note> {
    let mut sorted: Vec<&Note> = notes.iter().collect();
    sorted.sort_by_key(|note| std::cmp::Reverse(note.updated));
    sorted
}

pub(crate) fn list(notes: &[Note]) -> Vec<NoteInfo> {
    most_recent_first(notes)
        .into_iter()
        .map(|note| NoteInfo {
            id: note.id.clone(),
            title: note.title.clone(),
            updated: note.updated,
            bytes: note.text.len(),
        })
        .collect()
}

/// Ids of the notes whose title or text contains `query`, ignoring case, in
/// the order of `list`. An empty query matches every note. The lowercased
/// copies are zeroed when dropped; the buffers they outgrew while being
/// built are wiped by the app's allocator (`app/src/zeroing_alloc.rs`).
pub(crate) fn search(notes: &[Note], query: &str) -> Vec<String> {
    let query = Zeroizing::new(query.to_lowercase());
    most_recent_first(notes)
        .into_iter()
        .filter(|note| holds(&note.title, &query) || holds(&note.text, &query))
        .map(|note| note.id.clone())
        .collect()
}

/// `query` is already lowercase.
fn holds(text: &str, query: &str) -> bool {
    Zeroizing::new(text.to_lowercase()).contains(query)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note(id: &str, title: &str, text: &str, updated: u64) -> Note {
        Note {
            id: id.into(),
            title: title.into(),
            text: text.into(),
            created: 1,
            updated,
        }
    }

    #[test]
    fn a_title_is_trimmed_and_may_be_200_characters() {
        assert_eq!(check_title("  Shopping list \n").unwrap(), "Shopping list");
        let longest = "é".repeat(MAX_TITLE_CHARS);
        assert_eq!(check_title(&longest).unwrap(), longest);
    }

    #[test]
    fn a_title_over_200_characters_is_refused() {
        let long = "é".repeat(MAX_TITLE_CHARS + 1);

        assert!(matches!(check_title(&long), Err(Error::InvalidName(_))));
    }

    #[test]
    fn an_empty_or_blank_title_is_refused() {
        assert!(matches!(check_title(""), Err(Error::InvalidName(_))));
        assert!(matches!(check_title(" \t\n "), Err(Error::InvalidName(_))));
    }

    #[test]
    fn a_title_with_a_control_character_is_refused() {
        for bad in ["a\tb", "a\nb", "a\u{7f}b", "a\u{0}b"] {
            assert!(
                matches!(check_title(bad), Err(Error::InvalidName(_))),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn text_may_be_empty_or_1_mib_but_no_more() {
        assert!(check_text("").is_ok());
        assert!(check_text(&"x".repeat(MAX_TEXT_BYTES)).is_ok());
        assert!(matches!(
            check_text(&"x".repeat(MAX_TEXT_BYTES + 1)),
            Err(Error::TooLarge(_))
        ));
    }

    #[test]
    fn an_id_is_32_lowercase_hex_digits() {
        let id = new_id();

        assert_eq!(id.len(), 32);
        assert!(id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
        assert_ne!(id, new_id());
    }

    #[test]
    fn the_list_is_most_recent_first_and_has_no_text() {
        let notes = [note("a", "Old", "secret", 1), note("b", "New", "hi", 9)];

        let listed = list(&notes);

        assert_eq!(listed[0].id, "b");
        assert_eq!(listed[0].bytes, 2);
        assert_eq!(listed[1].id, "a");
        assert!(!format!("{listed:?}").contains("secret"));
    }

    #[test]
    fn search_matches_title_or_text_ignoring_case() {
        let notes = [
            note("a", "Wi-Fi", "router password", 1),
            note("b", "Door code", "1234 then ROUTER reset", 2),
            note("c", "Recipes", "flour", 3),
        ];

        assert_eq!(search(&notes, "router"), ["b", "a"]);
        assert_eq!(search(&notes, "WI-FI"), ["a"]);
        assert_eq!(search(&notes, "nothing"), Vec::<String>::new());
        assert_eq!(search(&notes, ""), ["c", "b", "a"]);
    }

    #[test]
    fn note_debug_output_hides_the_text() {
        let printed = format!("{:?}", note("a", "T", "sk-live-123", 1));

        assert!(!printed.contains("sk-live-123"));
    }
}
