//! The subset of Python `configparser` INI syntax `ansible.cfg` uses.
//!
//! `[section]` headers; `key = value` or `key: value`; `#` and `;` comment
//! lines; indented lines continue the previous value; keys are
//! case-insensitive (lowercased), section names are not. Inline comments
//! are not stripped (configparser's default, which ansible keeps).

use std::collections::BTreeMap;

use anyhow::{Result, bail};

/// Section name → key → value. Later duplicates win.
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Ini {
    sections: BTreeMap<String, BTreeMap<String, String>>,
}

impl Ini {
    pub fn parse(text: &str) -> Result<Self> {
        let mut ini = Ini::default();
        let mut section: Option<String> = None;
        let mut last_key: Option<String> = None;
        for (i, raw) in text.lines().enumerate() {
            let n = i + 1;
            let trimmed = raw.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
                // A blank line ends a multi-line value only in strict
                // configparser modes; ansible values never span blanks.
                if trimmed.is_empty() {
                    last_key = None;
                }
                continue;
            }
            let indented = raw.starts_with([' ', '\t']);
            if indented {
                if let (Some(s), Some(k)) = (&section, &last_key) {
                    let v = ini
                        .sections
                        .get_mut(s)
                        .and_then(|m| m.get_mut(k))
                        .expect("continued key exists");
                    if !v.is_empty() {
                        v.push('\n');
                    }
                    v.push_str(trimmed);
                    continue;
                }
            }
            if let Some(rest) = trimmed.strip_prefix('[') {
                let Some(name) = rest.strip_suffix(']') else {
                    bail!("line {n}: unterminated section header");
                };
                let name = name.trim().to_owned();
                ini.sections.entry(name.clone()).or_default();
                section = Some(name);
                last_key = None;
                continue;
            }
            let Some(s) = &section else {
                bail!("line {n}: key outside any [section]");
            };
            let split = trimmed.find(['=', ':']);
            let (key, value) = match split {
                Some(at) => (&trimmed[..at], trimmed[at + 1..].trim()),
                None => (trimmed, ""),
            };
            let key = key.trim().to_lowercase();
            if key.is_empty() {
                bail!("line {n}: empty key");
            }
            ini.sections
                .get_mut(s)
                .expect("section exists")
                .insert(key.clone(), value.to_owned());
            last_key = Some(key);
        }
        Ok(ini)
    }

    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.sections
            .get(section)
            .and_then(|m| m.get(&key.to_lowercase()))
            .map(String::as_str)
    }
}
