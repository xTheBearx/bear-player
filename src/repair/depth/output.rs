// Stage both interpretations before publishing either file.
use super::*;
use tempfile::NamedTempFile as Staged;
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

impl Job<'_> {
    fn stage(&mut self, moov: &[u8], parts: &[Part]) -> Saved<Staged> {
        index::active().ok_or(STOP)?;
        let file = self.fresh()?;
        write(&mut self.input, moov, parts, file.as_file(), self.report)?;
        Ok(file)
    }

    pub(in crate::repair) fn save_movie(
        &mut self,
        moov: &[u8],
        parts: &mut [Part],
        out: &Path,
    ) -> Result<(), String> {
        self.depth.confirm(parts)?;
        let main = self.stage(moov, parts)?;
        let second = if let Some((bits, record)) = self.depth.other.take() {
            let hevc = parts.iter_mut().find(|p| p.track.codec == Codec::Hevc);
            let part = hevc.ok_or(NOTHING)?;
            part.track.private = record;
            part.model = guess::model(part).ok_or(NOTHING)?;
            Some((self.stage(moov, parts)?, bits))
        } else {
            None
        };
        self.publish(main, second, out)
    }

    pub(in crate::repair) fn publish(
        &mut self,
        main: Staged,
        second: Option<(Staged, usize)>,
        out: &Path,
    ) -> Saved<()> {
        index::active().ok_or(STOP)?;
        self.depth.terminal = true;
        main.persist_noclobber(out).map_err(|e| e.to_string())?;
        if let Some((file, bits)) = second {
            self.depth.alternate = Some(publish(file, out, bits).map_err(|e| {
                let path = out.display();
                format!("Saved {path}. Could not save second copy ({e})")
            })?);
        }
        Ok(())
    }
}
