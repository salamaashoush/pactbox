//! GHC's `Data.Char` predicates, which the reference applies wherever it
//! classifies characters at run time and in its lexer's string escapes.
//! Rust's `char` methods disagree on some code points (`is_whitespace`
//! accepts U+0085 and U+2028, for one).

use unicode_general_category::{GeneralCategory, get_general_category};

/// GHC's `isAlpha`/`isLetter`: the five letter categories.
#[must_use]
pub fn is_letter(c: char) -> bool {
  matches!(
    get_general_category(c),
    GeneralCategory::UppercaseLetter
      | GeneralCategory::LowercaseLetter
      | GeneralCategory::TitlecaseLetter
      | GeneralCategory::ModifierLetter
      | GeneralCategory::OtherLetter
  )
}

/// GHC's `isAlphaNum`: letters and the three number categories.
#[must_use]
pub fn is_alpha_num(c: char) -> bool {
  is_letter(c)
    || matches!(
      get_general_category(c),
      GeneralCategory::DecimalNumber | GeneralCategory::LetterNumber | GeneralCategory::OtherNumber
    )
}

/// GHC's `Data.Char.isSpace`.
#[must_use]
pub fn is_space(c: char) -> bool {
  let u = u32::from(c);
  if u <= 0x377 {
    u == 0x20 || (0x09..=0x0d).contains(&u) || u == 0xa0
  } else {
    get_general_category(c) == GeneralCategory::SpaceSeparator
  }
}

#[cfg(test)]
mod tests {
  use super::is_space;

  #[test]
  fn matches_ghc_is_space() {
    for c in [
      ' ', '\t', '\n', '\u{0B}', '\u{0C}', '\r', '\u{A0}', '\u{2003}', '\u{3000}',
    ] {
      assert!(is_space(c), "{c:?}");
    }
    for c in ['\u{85}', '\u{2028}', '\u{2029}', '\u{200B}', 'a', '\0'] {
      assert!(!is_space(c), "{c:?}");
    }
  }
}
