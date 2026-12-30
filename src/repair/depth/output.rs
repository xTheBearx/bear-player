// Stage both interpretations before publishing either file.
mod writer;
use super::*;
use tempfile::NamedTempFile as Staged;
use verify::Expected;
type Saved<T> = Result<T, String>;

fn sibling(primary: &Path, bits: usize, serial: usize) -> PathBuf {
    let mut name = primary.file_stem().unwrap_or_default().to_owned();
    let suffix = match serial {
        1 => format!(" ({bits}-bit)"),
        _ => format!(" ({bits}-bit {serial})"),
    };
    name.push(suffix);
    if let Some(ext) = primary.extension() {
        name.push(".");
        name.push(ext);
    }
    primary.with_file_name(name)
}

fn publish(mut file: Staged, primary: &Path, bits: usize) -> Saved<PathBuf> {
    for serial in 1..=1000 {
        let path = sibling(primary, bits, serial);
        match file.persist_noclobber(&path) {
            Ok(_) => return Ok(path),
            Err(e) if e.error.kind() == std::io::ErrorKind::AlreadyExists => {
                file = e.file;
            }
            Err(e) => return Err(e.to_string()),
        }
    }
    Err("No free name for the second repair".into())
}

type Second = Option<(Staged, usize)>;

struct Movie {
    main: Staged,
    second: Second,
    record: Option<Vec<u8>>,
}

fn error(out: &Path, cause: impl std::fmt::Display) -> String {
    if index::active().is_none() {
        return STOP.into();
    }
    format!("Cannot save {} ({cause})", out.display())
}

impl Job<'_> {
    // Once a candidate has reached output, I/O errors must reach the user.
    // Trying another input format here can replace them with a false diagnosis.
    pub(in crate::repair) fn begin_output(&mut self) {
        self.depth.terminal = true;
    }

    pub(in crate::repair) fn staged(&self, out: &Path) -> Saved<Staged> {
        index::active().ok_or(STOP)?;
        self.fresh().map_err(|e| error(out, e))
    }

    fn movie_files(&mut self, out: &Path) -> Saved<Movie> {
        let main = self.staged(out)?;
        let (second, record) = match self.depth.other.take() {
            Some((bits, record)) => {
                let path = sibling(out, bits, 1);
                (Some((self.staged(&path)?, bits)), Some(record))
            }
            None => (None, None),
        };
        Ok(Movie {
            main,
            second,
            record,
        })
    }

    pub(in crate::repair) fn save_movie(
        &mut self,
        moov: &[u8],
        parts: &mut [Part],
        out: &Path,
    ) -> Saved<()> {
        self.depth.confirm(parts)?;
        self.begin_output();
        let mut files = self.movie_files(out)?;
        let expected = Expected::movie(parts);
        let result = writer::movie(self, moov, parts, &mut files);
        result.map_err(|e| error(out, e))?;
        self.publish(files.main, files.second, out, expected)
    }

    pub(in crate::repair) fn publish(
        &mut self,
        main: Staged,
        second: Second,
        out: &Path,
        expected: Expected,
    ) -> Saved<()> {
        index::active().ok_or(STOP)?;
        (self.report)("Checking the repaired file…".into());
        let depth = self.depth.selected.and_then(RepairDepth::requested);
        let check = expected.check(&main, depth, second.as_ref());
        self.depth.stats = Some(check.map_err(|e| error(out, e))?);
        // Cancellation before this point drops both temporary files.
        index::active().ok_or(STOP)?;
        main.persist_noclobber(out).map_err(|e| error(out, e))?;
        if let Some((file, bits)) = second {
            self.depth.alternate = Some(publish(file, out, bits).map_err(|e| {
                let path = out.display();
                format!("Saved {path}. Could not save second copy ({e})")
            })?);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
