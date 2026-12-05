//! `--lf FILE`: a copy of the output, appended (default) or replaced with
//! `--la false`. Written only when asked: unlike ade, no log file is left
//! in the working directory by default.

use std::io::Write;

use super::args::{Common, TrueFalse};

pub struct LogFile(Option<std::fs::File>);

impl LogFile {
    pub fn open(c: &Common) -> Self {
        let Some(path) = &c.log_file else {
            return Self(None);
        };
        let append = c.log_append != Some(TrueFalse::False);
        let file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .append(append)
            .truncate(!append)
            .open(path);
        match file {
            Ok(f) => Self(Some(f)),
            Err(e) => {
                eprintln!("warning: cannot write log file {}: {e}", path.display());
                Self(None)
            }
        }
    }

    pub fn write(&mut self, text: &str) {
        if let Some(f) = &mut self.0 {
            let plain = console::strip_ansi_codes(text);
            // A log write failing must not fail the command.
            let _ = f.write_all(plain.as_bytes());
        }
    }
}
