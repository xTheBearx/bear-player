//! Read and write named queues and bookmarks on the storage worker.

use super::*;
use std::sync::atomic::{AtomicBool, Ordering};
use storage::Kind;

type Catalog = (Vec<PathBuf>, Vec<Bookmark>);

fn catalog(dir: &Path) -> Result<Catalog, String> {
    let mut saved = vec![];
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok((saved, vec![]));
        }
        Err(e) => return Err(format!("Cannot read playlists · {e}")),
    };
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        if matches!(extension(&path).as_str(), "m3u8" | "smart") {
            saved.push(path);
        }
        if saved.len() == 1000 {
            break;
        }
    }
    saved.sort();
    Ok((saved, read_bookmarks(&dir.join("bookmarks.txt"))?))
}

impl Player {
    fn storage(&self) -> Option<PathBuf> {
        Some(self.ui.history.file.as_ref()?.parent()?.join("playlists"))
    }
    pub(in crate::desktop) fn discover(&mut self) {
        self.ui.lib.saved.clear();
        self.ui.lib.marks.clear();
        let Some(dir) = self.storage() else { return };
        let source = dir.clone();
        let read = move || catalog(&dir);
        let status = self.schedule(Kind::Discovery, read, move |p, result| {
            if p.storage() != Some(source) {
                return;
            }
            match result {
                Ok(data) => (p.ui.lib.saved, p.ui.lib.marks) = data,
                Err(e) => p.msg = e,
            }
        });
        if let Err(e) = status {
            self.msg = e;
        }
    }

    fn save_name(&self) -> Result<String, String> {
        let name = self.ui.lib.input.trim().to_owned();
        if name.is_empty()
            || name.len() > 125
            || name.contains([
                '/', '\\', ':', '\r', '\n', '\t', '*', '?', '"', '<', '>', '|',
            ])
            || name.starts_with('.')
        {
            return Err("Choose a short name without path separators".into());
        }
        Ok(name)
    }

    pub(in crate::desktop) fn save_named(&mut self, bookmark: bool) -> Result<(), String> {
        let name = self.save_name()?;
        let dir = self.storage().ok_or("Local history is disabled")?;
        if bookmark {
            return self.save_mark(dir, name);
        }
        let task = Named {
            dir,
            name,
            list: self.list.clone(),
            smart: self.ui.lib.smart,
            query: self.ui.lib.query.clone(),
            filter: self.ui.lib.filter,
        };
        self.save_task(task)
    }

    fn save_task(&mut self, task: Named) -> Result<(), String> {
        let target = self.ui.lib.save_target();
        let all = !task.smart && task.filter == 0 && task.query.is_empty();
        self.schedule(
            Kind::Save,
            move || task.write(),
            move |p, answer| match answer {
                Ok((name, list)) => {
                    if p.ui.lib.matches_target(&target) && list == p.list {
                        p.ui.lib.name = name;
                        if all {
                            p.playlist_saved();
                        }
                    }
                    p.discover();
                    p.msg = "Playlist saved".into();
                }
                Err(e) => p.msg = format!("Playlist save failed · {e}"),
            },
        )
    }

    fn save_mark(&mut self, dir: PathBuf, name: String) -> Result<(), String> {
        if self.media.as_ref().ok_or("Open a track first")?.source.live {
            return Err("Live streams cannot seek to a bookmark".into());
        }
        let path = self.list.get(self.idx).ok_or("Open a track first")?.clone();
        let pos = self.pos;
        let write = move || {
            fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
            add_bookmark(&dir.join("bookmarks.txt"), name, &path, pos)
        };
        self.schedule(Kind::Save, write, |p, result| match result {
            Ok(entries) => {
                p.ui.lib.marks = entries;
                p.msg = "Bookmark saved".into();
            }
            Err(e) => p.msg = format!("Bookmark save failed · {e}"),
        })
    }

    pub(in crate::desktop) fn open_saved(&mut self, i: usize) -> Result<(), String> {
        let path = self.ui.lib.saved.get(i).ok_or("Missing playlist")?.clone();
        let read = move |_: &AtomicBool| read_saved(path);
        self.read_queue(true, read, Player::review_playlist)
    }

    pub(in crate::desktop) fn use_saved(&mut self, saved: Saved, entries: Vec<PathBuf>) {
        let name = saved.name;
        let Some((filter, query)) = saved.rule else {
            return self.show_saved(name, entries);
        };
        let run = move |stop: &AtomicBool| scan(entries, filter, query, stop);
        let status = self.read_queue(true, run, move |p, (list, missed)| {
            p.show_saved(name, list);
            if missed != 0 {
                p.msg = format!("Retry playlist · {missed} folders unreadable");
            }
        });
        if let Err(e) = status {
            self.msg = e;
        }
    }

    fn show_saved(&mut self, name: String, list: Vec<PathBuf>) {
        if list.is_empty() {
            self.msg = "No matching tracks".into();
            return;
        }
        self.switch_tab(None);
        self.ui.lib.name = name;
        self.list = list;
        self.load(0);
    }
}

fn scan(
    entries: Vec<PathBuf>,
    filter: usize,
    query: String,
    stop: &AtomicBool,
) -> Result<(Vec<PathBuf>, usize), String> {
    let rule = Library {
        query,
        filter,
        ..Default::default()
    };
    let mut all = vec![];
    let mut missed = 0;
    for folder in entries {
        if stop.load(Ordering::Acquire) {
            return Err("Cancelled".into());
        }
        match files::folder(&folder) {
            Ok(paths) => {
                let valid = paths.into_iter().filter(|p| rule.accepts(p));
                all.extend(valid);
            }
            Err(_) => missed += 1,
        }
    }
    all.sort_by_cached_key(|p| natural(p));
    Ok((all, missed))
}

struct Named {
    dir: PathBuf,
    name: String,
    list: Vec<PathBuf>,
    smart: bool,
    query: String,
    filter: usize,
}

impl Named {
    fn write(self) -> Result<(String, Vec<PathBuf>), String> {
        let Self {
            dir,
            name,
            list,
            smart,
            query,
            filter,
        } = self;
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let ext = if smart { "smart" } else { "m3u8" };
        let dest = dir.join(format!("{name}.{ext}"));
        if dest.try_exists().map_err(|e| e.to_string())? {
            return Err("That playlist name already exists".into());
        }
        if smart {
            write_rule(&dest, &list, filter, query)?;
        } else {
            write_filtered(&dest, &list, filter, query)?;
        }
        Ok((name, list))
    }
}

fn write_filtered(
    dest: &Path,
    list: &[PathBuf],
    filter: usize,
    query: String,
) -> Result<(), String> {
    let rule = Library {
        query,
        filter,
        ..Default::default()
    };
    let selected = list
        .iter()
        .filter(|p| rule.accepts(p))
        .cloned()
        .collect::<Vec<_>>();
    files::save(dest, &selected)
}

fn write_rule(dest: &Path, list: &[PathBuf], filter: usize, query: String) -> Result<(), String> {
    let roots = list
        .iter()
        .filter(|p| !bear_player::network::remote(p))
        .filter_map(|p| std::path::absolute(p).ok())
        .filter_map(|p| p.parent().map(PathBuf::from))
        .collect::<std::collections::BTreeSet<_>>();
    if roots.is_empty() {
        return Err("Add tracks before saving a folder rule".into());
    }
    let mut content = format!("{}\n{}\n", filter, query);
    for root in roots {
        let p = root.to_str().ok_or("Invalid folder name")?;
        if p.contains(['\n', '\r']) {
            return Err("Invalid folder name".into());
        }
        content.push_str(p);
        content.push('\n');
    }
    files::atomic(dest, &content).map_err(|e| e.to_string())
}

type ParsedRule = (Vec<PathBuf>, Option<(usize, String)>);

fn read_rule(data: &str) -> Result<ParsedRule, String> {
    let mut lines = data.lines();
    let filter = lines
        .next()
        .and_then(|s| s.parse::<usize>().ok())
        .filter(|&n| n < 4)
        .ok_or("Invalid rule")?;
    let query = lines.next().ok_or("Missing filter")?.to_owned();
    let folders = lines
        .take(512)
        .map(PathBuf::from)
        .filter(|p| !bear_player::network::remote(p))
        .collect();
    Ok((folders, Some((filter, query))))
}

fn read_saved(path: PathBuf) -> Result<playlist::Pending, String> {
    let data = read_text(&path, 16 << 20)?;
    let (files, rule) = if extension(&path) == "smart" {
        read_rule(&data)?
    } else {
        (parse_playlist(&path, &data, true), None)
    };
    if files.is_empty() {
        return Err("No matching tracks".into());
    }
    let name = path
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    let mut batch = playlist::Pending::new(true);
    batch.saved = Some(Saved { name, rule });
    batch.extend(&path, files);
    Ok(batch)
}

#[test]
fn scan_reports_unavailable_folders_separately_from_empty_results() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    let empty = dir.path().to_owned();
    let stop = AtomicBool::new(false);
    let result = scan(vec![empty.clone(), missing], 0, String::new(), &stop);
    assert_eq!(result.unwrap(), (vec![], 1));
    assert!(catalog(&empty).unwrap().0.is_empty());
    fs::write(empty.join("bookmarks.txt"), "bad").unwrap();
    assert!(catalog(&empty).is_err());
    stop.store(true, Ordering::Release);
    assert!(scan(vec![empty], 0, String::new(), &stop).is_err());
}
