//! Sets of chain ids written as ranges, the keys of a `payloadProviders`
//! entry: `*`, `5`, `0-19`, `20-`, `-19` and unions of them joined by
//! commas (`0-11,13-`), as chainweb-node parses them with the `range`
//! package and prints them normalised to inclusive bounds.

use std::fmt;

use pactbox_chainweb_version::ChainId;

/// Disjoint, sorted inclusive intervals; `None` as an upper bound is
/// unbounded.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ranges(Vec<(u32, Option<u32>)>);

impl Ranges {
  /// Every chain.
  #[must_use]
  pub fn all() -> Self {
    Self(vec![(0, None)])
  }

  #[must_use]
  pub fn single(chain: ChainId) -> Self {
    Self(vec![(chain.0, Some(chain.0))])
  }

  /// Parses a key such as `*`, `3`, `0-19`, `20-`, `-19` or `0-11,13-`.
  ///
  /// # Errors
  ///
  /// A key that is none of these.
  pub fn parse(key: &str) -> Result<Self, String> {
    let bad = || format!("failed to parse chain range: \"{key}\"");
    let number = |s: &str| s.trim().parse::<u32>().map_err(|_| bad());
    let mut spans = Vec::new();
    for part in key.split(',') {
      let part = part.trim();
      let span = if part == "*" {
        (0, None)
      } else if let Some(upper) = part.strip_prefix('-') {
        (0, Some(number(upper)?))
      } else if let Some(lower) = part.strip_suffix('-') {
        (number(lower)?, None)
      } else if let Some((lower, upper)) = part.split_once('-') {
        let (lower, upper) = (number(lower)?, number(upper)?);
        if lower > upper {
          return Err(bad());
        }
        (lower, Some(upper))
      } else {
        let n = number(part)?;
        (n, Some(n))
      };
      spans.push(span);
    }
    Ok(Self::normal(spans))
  }

  fn normal(mut spans: Vec<(u32, Option<u32>)>) -> Self {
    spans.sort_unstable();
    let mut out: Vec<(u32, Option<u32>)> = Vec::new();
    for (lo, hi) in spans {
      match out.last_mut() {
        Some((_, last)) if last.is_none_or(|l| l.checked_add(1).is_none_or(|next| lo <= next)) => {
          *last = match (*last, hi) {
            (None, _) | (_, None) => None,
            (Some(a), Some(b)) => Some(a.max(b)),
          };
        },
        _ => out.push((lo, hi)),
      }
    }
    Self(out)
  }

  #[must_use]
  pub fn is_empty(&self) -> bool {
    self.0.is_empty()
  }

  #[must_use]
  pub fn contains(&self, chain: ChainId) -> bool {
    self
      .0
      .iter()
      .any(|&(lo, hi)| chain.0 >= lo && hi.is_none_or(|h| chain.0 <= h))
  }

  #[must_use]
  pub fn union(&self, other: &Self) -> Self {
    Self::normal(self.0.iter().chain(&other.0).copied().collect())
  }

  /// The chains of `self` that are not in `other`.
  #[must_use]
  pub fn minus(&self, other: &Self) -> Self {
    let mut out = Vec::new();
    for &(lo, hi) in &self.0 {
      let mut pieces = vec![(lo, hi)];
      for &(olo, ohi) in &other.0 {
        let mut next = Vec::new();
        for (plo, phi) in pieces {
          let below = olo
            .checked_sub(1)
            .filter(|&b| b >= plo)
            .map(|b| (plo, Some(phi.map_or(b, |p| p.min(b)))));
          let above = ohi
            .and_then(|o| o.checked_add(1))
            .filter(|&a| phi.is_none_or(|p| a <= p))
            .map(|a| (a.max(plo), phi));
          let overlaps = phi.is_none_or(|p| olo <= p) && ohi.is_none_or(|o| plo <= o);
          if overlaps {
            next.extend(below);
            next.extend(above);
          } else {
            next.push((plo, phi));
          }
        }
        pieces = next;
      }
      out.extend(pieces);
    }
    Self::normal(out)
  }
}

impl fmt::Display for Ranges {
  fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
    for (i, &(lo, hi)) in self.0.iter().enumerate() {
      if i > 0 {
        f.write_str(",")?;
      }
      match hi {
        Some(h) if h == lo => write!(f, "{lo}")?,
        Some(h) if lo == 0 => write!(f, "-{h}")?,
        Some(h) => write!(f, "{lo}-{h}")?,
        None if lo == 0 => f.write_str("*")?,
        None => write!(f, "{lo}-")?,
      }
    }
    Ok(())
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  fn r(text: &str) -> Ranges {
    Ranges::parse(text).expect(text)
  }

  #[test]
  fn keys_parse_and_print_normalised() {
    for (key, printed) in [
      ("*", "*"),
      ("0-", "*"),
      ("5", "5"),
      ("0-19", "-19"),
      ("-19", "-19"),
      ("20-", "20-"),
      ("0-11,13-", "-11,13-"),
      ("3,1,2", "1-3"),
      ("20-24, 25-97", "20-97"),
    ] {
      assert_eq!(r(key).to_string(), printed, "{key}");
    }
    for bad in ["", "a", "5-3", "1-2-3", "chain-1", "--1"] {
      assert!(Ranges::parse(bad).is_err(), "{bad}");
    }
  }

  #[test]
  fn subtracting_a_chain_splits_a_range() {
    assert_eq!(r("*").minus(&r("12")).to_string(), "-11,13-");
    assert_eq!(r("0-19").minus(&r("0-19")), Ranges::default());
    assert_eq!(r("10-30").minus(&r("0-14,20-")).to_string(), "15-19");
    assert_eq!(r("5").minus(&r("6")).to_string(), "5");
    assert!(r("0-11,13-").contains(ChainId(97)));
    assert!(!r("0-11,13-").contains(ChainId(12)));
    assert_eq!(r("1").union(&r("2")).to_string(), "1-2");
  }
}
