//! Read a dropped or opened batch in the original order before queue review.

use super::*;
use playlist::Pending;

fn expand(path: PathBuf, batch: &mut Pending) -> Result<(), String> {
    if bear_player::network::remote(&path) {
        batch.files.push(path);
    } else if matches!(
        extension(&path).as_str(),
        "srt" | "vtt" | "ass" | "ssa" | "sub" | "idx" | "sup"
    ) {
        batch.captions.push(path);
    } else if let Some(titles) = disc_entries(&path) {
        batch.files.extend(titles);
    } else if path.is_dir() {
        batch.files.extend(files::folder(&path)?);
    } else if matches!(extension(&path).as_str(), "pls" | "m3u" | "m3u8") {
        let text = read_text(&path, 16 << 20)?;
        batch.extend(&path, parse_playlist(&path, &text, true));
    } else {
        batch.files.push(path);
    }
    Ok(())
}

fn expand_batch(paths: Vec<PathBuf>, replace: bool, stop: &AtomicBool) -> Result<Pending, String> {
    let mut batch = Pending::new(replace);
    for path in paths {
        if stop.load(Ordering::Acquire) {
            return Err("Cancelled".into());
        }
        expand(path, &mut batch)?;
    }
    Ok(batch)
}

impl Player {
    pub(in crate::desktop) fn cancel_import(&mut self) {
        self.ui.storage.cancel_reads();
    }

    pub(in crate::desktop) fn read_queue<T: Send + 'static>(
        &mut self,
        replace: bool,
        work: impl FnOnce(&AtomicBool) -> Result<T, String> + Send + 'static,
        apply: impl FnOnce(&mut Player, T) + Send + 'static,
    ) -> Result<(), String> {
        if replace {
            self.cancel_import();
        }
        let token = self.ui.storage.cancel.clone();
        let guard = token.clone();
        let read = move || work(&token);
        self.schedule(Kind::Import, read, move |p, result| {
            if guard.load(Ordering::Acquire) {
                return;
            }
            match result {
                Ok(items) => apply(p, items),
                Err(e) => p.msg = format!("Cannot open list · {e}"),
            }
        })
    }

    pub(in crate::desktop) fn ingest(&mut self, paths: Vec<PathBuf>, replace: bool) {
        self.ingest_at(paths, replace, None);
    }

    pub(in crate::desktop) fn ingest_at(
        &mut self,
        paths: Vec<PathBuf>,
        replace: bool,
        position: Option<f64>,
    ) {
        let load = move |stop: &AtomicBool| expand_batch(paths, replace, stop);
        let status = self.read_queue(replace, load, move |p, items| {
            let mut batch = p.playlist_batch(replace);
            batch.append(items);
            if position.is_some() {
                batch.position = position;
            }
            p.review_playlist(batch);
        });
        if let Err(error) = status {
            self.msg = error;
        }
    }
}
