//! Just enough PEP 440 to test an installed ansible-core version against a
//! collection's `requires_ansible` (`>=2.15.0`, `>=2.16,<2.19`, `~=2.17`,
//! `==2.19.*`). Pre-releases (`2.20.0rc1`, `2.21.0.dev0`) are accepted, as
//! `pip check` does.

use std::cmp::Ordering;

/// A parsed version: release numbers, then a phase rank and number
/// (dev < a < b < rc < final < post).
#[derive(Debug, Clone, PartialEq, Eq)]
struct Version {
    release: Vec<u64>,
    phase: (u8, u64),
}

const FINAL: u8 = 4;

fn parse(raw: &str) -> Option<Version> {
    let s = raw
        .trim()
        .trim_start_matches(['v', 'V'])
        .to_ascii_lowercase();
    let s = s.split('+').next()?; // local version
    let digits_end = s
        .char_indices()
        .find(|&(i, c)| {
            !(c.is_ascii_digit()
                || (c == '.' && s[i + 1..].starts_with(|d: char| d.is_ascii_digit())))
        })
        .map_or(s.len(), |(i, _)| i);
    let release = s[..digits_end]
        .split('.')
        .map(|p| p.parse().ok())
        .collect::<Option<Vec<u64>>>()?;
    let rest = s[digits_end..].trim_start_matches(['.', '-', '_']);
    let phase = if rest.is_empty() {
        (FINAL, 0)
    } else {
        let (rank, tail) = [
            ("dev", 0),
            ("alpha", 1),
            ("a", 1),
            ("beta", 2),
            ("b", 2),
            ("rc", 3),
            ("c", 3),
            ("post", 5),
        ]
        .iter()
        .find_map(|&(p, r)| rest.strip_prefix(p).map(|t| (r, t)))?;
        // anything after the first phase (e.g. `rc1.dev0`) is ignored
        let num: String = tail.chars().take_while(char::is_ascii_digit).collect();
        (rank, num.parse().unwrap_or(0))
    };
    Some(Version { release, phase })
}

fn cmp_release(a: &[u64], b: &[u64]) -> Ordering {
    let n = a.len().max(b.len());
    (0..n)
        .map(|i| a.get(i).unwrap_or(&0).cmp(b.get(i).unwrap_or(&0)))
        .find(|o| o.is_ne())
        .unwrap_or(Ordering::Equal)
}

fn cmp(a: &Version, b: &Version) -> Ordering {
    cmp_release(&a.release, &b.release).then(a.phase.cmp(&b.phase))
}

/// Whether `version` satisfies every clause of `spec`. `None` when either
/// cannot be parsed.
pub fn satisfies(spec: &str, version: &str) -> Option<bool> {
    let have = parse(version)?;
    for clause in spec.split(',').map(str::trim).filter(|c| !c.is_empty()) {
        let op_len = clause
            .find(|c: char| !"<>=!~".contains(c))
            .unwrap_or(clause.len());
        let (op, raw) = (&clause[..op_len], clause[op_len..].trim());
        let ok = if let Some(prefix) = raw.strip_suffix(".*") {
            let want = parse(prefix)?;
            let same = have.release.len() >= want.release.len()
                && have.release[..want.release.len()] == want.release[..];
            match op {
                "==" => same,
                "!=" => !same,
                _ => return None,
            }
        } else {
            let want = parse(raw)?;
            let o = cmp(&have, &want);
            match op {
                "==" | "===" => o.is_eq(),
                "!=" => o.is_ne(),
                ">=" => o.is_ge(),
                "<=" => o.is_le(),
                ">" => o.is_gt(),
                // `<2.17` excludes 2.17 pre-releases (PEP 440).
                "<" => {
                    o.is_lt()
                        && !(want.phase.0 == FINAL
                            && have.phase.0 < FINAL
                            && cmp_release(&have.release, &want.release).is_eq())
                }
                "~=" => {
                    if want.release.len() < 2 {
                        return None;
                    }
                    let prefix = &want.release[..want.release.len() - 1];
                    o.is_ge()
                        && have.release.len() >= prefix.len()
                        && cmp_release(&have.release[..prefix.len()], prefix).is_eq()
                }
                _ => return None,
            }
        };
        if !ok {
            return Some(false);
        }
    }
    Some(true)
}

/// Whether installed collection version `version` satisfies a collection
/// dependency range (`*`, `>=1.0.0`, `>=1.0.0,<2.0.0`, `1.2.3`), as
/// ansible-galaxy reads them: a pre-release counts when its ordering
/// fits. `None` when either cannot be parsed.
pub fn collection_satisfies(spec: &str, version: &str) -> Option<bool> {
    let spec = spec.trim();
    let v = semver::Version::parse(version).ok()?;
    if spec.is_empty() || spec == "*" {
        return Some(true);
    }
    // Galaxy ranges are PEP 440-like (`!=` too) and versions are SemVer,
    // so the same ordering applies.
    let galaxy = spec.replace(' ', "");
    if !galaxy.starts_with(|c: char| "<>=!~".contains(c)) {
        let want = semver::Version::parse(&galaxy).ok()?;
        return Some(v == want);
    }
    let pep = galaxy.replace('-', "");
    satisfies(&pep, &version.replace('-', ""))
}
