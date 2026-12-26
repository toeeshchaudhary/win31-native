//! The Cardfile file format.
//!
//! A signature and the number of cards, a 52 byte index entry per card, then the card contents.
//! `MGC` is the format of Windows 3.0, which 3.1 reads as well; 3.1 itself writes `RRG` files,
//! which may contain embedded objects. Cards with pictures or objects cannot be represented here,
//! so such files are refused rather than damaged by the next save.

use crate::font::{from_ansi, to_ansi};

/// Longest index line in characters.
pub const MAX_INDEX: usize = 39;
const ENTRY: usize = 52;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Card {
    pub index: String,
    pub text: String,
}

fn u16_at(data: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_le_bytes(data.get(at..at.checked_add(2)?)?.try_into().ok()?)))
}

pub fn parse(data: &[u8]) -> Result<Vec<Card>, &'static str> {
    const DAMAGED: &str = "This is not a valid Cardfile file.";
    let count_at = match data.get(..3) {
        Some(b"MGC") => 3,
        Some(b"RRG") => 7, // after the number of the last object
        Some(b"DKO") => return Err("Cardfile files made by Windows NT cannot be opened."),
        _ => return Err(DAMAGED),
    };
    let count = u16_at(data, count_at).ok_or(DAMAGED)?;
    let text = |bytes: &[u8]| -> String {
        let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
        bytes[..end].iter().map(|b| from_ansi(*b)).collect()
    };
    let mut cards = Vec::new();
    for i in 0..count {
        let at = count_at + 2 + i * ENTRY;
        let entry = data.get(at..at + ENTRY).ok_or(DAMAGED)?;
        let body = u32::from_le_bytes([entry[6], entry[7], entry[8], entry[9]]) as usize;
        if u16_at(data, body).ok_or(DAMAGED)? != 0 {
            return Err("This file has cards with pictures, which are not supported.");
        }
        let start = body + 4;
        let len = u16_at(data, body + 2).ok_or(DAMAGED)?;
        let contents = data.get(start..start + len).ok_or(DAMAGED)?;
        let contents = text(contents).replace("\r\n", "\n");
        cards.push(Card { index: text(&entry[11..51]), text: contents });
    }
    if cards.is_empty() { Err(DAMAGED) } else { Ok(cards) }
}

pub fn build(cards: &[Card]) -> Result<Vec<u8>, String> {
    let count = u16::try_from(cards.len()).map_err(|_| "There are too many cards.")?;
    let mut head = b"MGC".to_vec();
    head.extend(count.to_le_bytes());
    let base = head.len() + cards.len() * ENTRY;
    let mut bodies = Vec::new();
    for card in cards {
        let foreign = || {
            format!("The card \"{}\" has characters that a Cardfile file cannot hold.", card.index)
        };
        let index = to_ansi(&card.index).ok_or_else(foreign)?;
        let text = to_ansi(&card.text.replace('\n', "\r\n")).ok_or_else(foreign)?;
        let len = u16::try_from(text.len())
            .map_err(|_| format!("The card \"{}\" is too long.", card.index))?;
        let mut entry = [0; ENTRY];
        entry[6..10].copy_from_slice(&((base + bodies.len()) as u32).to_le_bytes());
        let n = index.len().min(MAX_INDEX);
        entry[11..11 + n].copy_from_slice(&index[..n]);
        head.extend(entry);
        bodies.extend([0, 0]);
        bodies.extend(len.to_le_bytes());
        bodies.extend(text);
    }
    head.extend(bodies);
    Ok(head)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(index: &str, text: &str) -> Card {
        Card { index: index.into(), text: text.into() }
    }

    #[test]
    fn round_trip() {
        let cards =
            [card("Allen, B\u{e9}a", "555-1234\nSeattle"), card("", ""), card("Z", "\u{2014}")];
        let data = build(&cards).unwrap();
        assert_eq!(&data[..5], b"MGC\x03\0");
        assert_eq!(parse(&data).unwrap(), cards);
        // The same cards as Windows 3.1 stores them.
        let mut rrg = b"RRG\0\0\0\0\x01\0".to_vec();
        rrg.extend(&build(&[card("A", "b")]).unwrap()[5..]);
        rrg[9 + 6] += 4;
        assert_eq!(parse(&rrg).unwrap(), [card("A", "b")]);
    }

    #[test]
    fn refused() {
        let good = build(&[card("A", "text")]).unwrap();
        for n in 0..good.len() {
            assert!(parse(&good[..n]).is_err(), "{n}");
        }
        let mut picture = good.clone();
        picture[57] = 9;
        assert!(parse(&picture).unwrap_err().contains("pictures"));
        assert!(build(&[card("A", "\u{416}")]).is_err());
        assert!(build(&[card("A", &"x".repeat(70_000))]).is_err());
    }
}
