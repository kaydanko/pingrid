//! Version order of the store's update protocol (selfMarket docs/app-updates.md, §2):
//! numbers between dots compare left to right (`0.10.0` > `0.9.3`), and a
//! suffix after `-` marks a pre-release, lower than the same version without
//! it (`1.0.0-beta` < `1.0.0`). Build metadata after `+` is ignored.

use std::cmp::Ordering;

/// `None` when either side is not a version at all.
pub fn compare(a: &str, b: &str) -> Option<Ordering> {
    Some(Version::parse(a)?.cmp(&Version::parse(b)?))
}

/// Is `candidate` strictly newer than `current`? Equal, older or unreadable: no.
pub fn is_newer(candidate: &str, current: &str) -> bool {
    compare(candidate, current) == Some(Ordering::Greater)
}

pub fn is_valid(v: &str) -> bool {
    Version::parse(v).is_some()
}

struct Version<'a> {
    core: Vec<u64>,
    pre: Option<&'a str>,
}

impl<'a> Version<'a> {
    fn parse(s: &'a str) -> Option<Self> {
        // After `-` and `+` only dot-separated [0-9A-Za-z-], as in semver: the
        // version goes into a file name, so nothing else may get through.
        let (s, build) = match s.split_once('+') {
            Some((v, build)) => (v, Some(build)),
            None => (s, None),
        };
        let (core, pre) = match s.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (s, None),
        };
        if pre.is_some_and(|p| !identifiers(p)) || build.is_some_and(|b| !identifiers(b)) {
            return None;
        }
        let core = core
            .split('.')
            .map(|part| {
                if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                    None
                } else {
                    part.parse::<u64>().ok()
                }
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self { core, pre })
    }

    fn cmp(&self, other: &Self) -> Ordering {
        // Missing parts count as zero: 1.2 == 1.2.0.
        let len = self.core.len().max(other.core.len());
        for i in 0..len {
            let a = self.core.get(i).copied().unwrap_or(0);
            let b = other.core.get(i).copied().unwrap_or(0);
            match a.cmp(&b) {
                Ordering::Equal => {}
                unequal => return unequal,
            }
        }
        match (self.pre, other.pre) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(a), Some(b)) => compare_pre(a, b),
        }
    }
}

/// Pre-release identifiers, as semver orders them: numeric ones by value and
/// below alphanumeric ones, the rest by ASCII; a shorter list is lower.
fn compare_pre(a: &str, b: &str) -> Ordering {
    let mut a = a.split('.');
    let mut b = b.split('.');
    loop {
        match (a.next(), b.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) => {
                let order = match (numeric(x), numeric(y)) {
                    (Some(x), Some(y)) => x.cmp(&y),
                    (Some(_), None) => Ordering::Less,
                    (None, Some(_)) => Ordering::Greater,
                    (None, None) => x.cmp(y),
                };
                if order != Ordering::Equal {
                    return order;
                }
            }
        }
    }
}

/// One or more dot-separated identifiers of [0-9A-Za-z-].
fn identifiers(s: &str) -> bool {
    s.split('.').all(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'))
}

fn numeric(s: &str) -> Option<u64> {
    if s.bytes().all(|b| b.is_ascii_digit()) {
        s.parse().ok()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_compare_as_numbers_not_text() {
        assert!(is_newer("0.10.0", "0.9.3"));
        assert!(!is_newer("0.9.3", "0.10.0"));
        assert!(is_newer("0.2.0", "0.1.2"));
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(is_newer("0.1.10", "0.1.9"));
    }

    #[test]
    fn equal_or_older_is_not_an_update() {
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
        assert!(!is_newer("1.2", "1.2.0"));
        assert!(!is_newer("1.2.0", "1.2"));
        assert_eq!(compare("1.0.0+build.7", "1.0.0"), Some(Ordering::Equal));
    }

    #[test]
    fn a_pre_release_is_below_its_release() {
        assert!(is_newer("1.0.0", "1.0.0-beta"));
        assert!(!is_newer("1.0.0-beta", "1.0.0"));
        assert!(is_newer("1.0.0-beta", "0.9.9"));
        assert!(is_newer("1.0.1-alpha", "1.0.0"));
    }

    #[test]
    fn pre_releases_order_like_semver() {
        assert!(is_newer("1.0.0-beta", "1.0.0-alpha"));
        assert!(is_newer("1.0.0-beta.2", "1.0.0-beta.1"));
        assert!(is_newer("1.0.0-beta.11", "1.0.0-beta.2"));
        assert!(is_newer("1.0.0-rc.1", "1.0.0-beta.11"));
        assert!(is_newer("1.0.0-alpha.1", "1.0.0-alpha"));
        assert!(is_newer("1.0.0-alpha.beta", "1.0.0-alpha.1"));
    }

    #[test]
    fn garbage_is_never_newer() {
        for bad in ["", " ", "abc", "1..2", "1.x.0", "v1.0.0", "1.0.0-", "1.0.0-beta..1", "-1.0", "1.0.0 beta"] {
            assert!(!is_valid(bad), "{bad:?} should not parse");
            assert!(!is_newer(bad, "0.1.0"), "{bad:?} must not count as an update");
            assert!(!is_newer("9.9.9", bad), "nothing is newer than garbage {bad:?}");
        }
    }

    #[test]
    fn a_version_cannot_carry_a_path() {
        // The version names the downloaded file: pingrid-{version}.{ext}.
        for bad in ["1.0.0+/../../x", "1.0.0+..", "1.0.0-a/b", "1.0.0+a\\b", "1.0.0-be ta", "1.0.0+", " 1.0.0", "1.0.0\n"] {
            assert!(!is_valid(bad), "{bad:?} should not parse");
        }
        for good in ["1.0.0-beta-2", "1.0.0+build.7", "1.0.0-rc.1+exp.sha.5114f85"] {
            assert!(is_valid(good), "{good:?} should parse");
        }
    }
}
