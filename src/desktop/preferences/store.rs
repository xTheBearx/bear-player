//! Validate complete profiles and publish drafts only after the write reply.
use super::*;
use bindings::COMMANDS;
use storage::Kind;
type Saved = Result<Draft, String>;
use std::{io, path::Path};

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    hidden: Vec<String>,
    keys: Vec<(String, String, bool)>,
}

const BAD: &str = "Cannot read preferences.json. Repair it and restart.";

fn read(path: &Path) -> Result<Option<Settings>, String> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(BAD.into()),
        Ok(_) => (),
    }
    let text = read_text(path, 32 << 10).map_err(|_| BAD)?;
    let data: Settings = serde_json::from_str(&text).map_err(|_| BAD)?;
    if data.hidden.iter().any(|s| !toolbar::known(s)) {
        return Err(BAD.into());
    }
    Ok(Some(data))
}

impl Player {
    fn preference_path(&self) -> Option<PathBuf> {
        let history = self.ui.history.file.as_ref()?;
        Some(history.with_file_name("preferences.json"))
    }

    pub(in crate::desktop) fn load_preferences(&mut self) {
        let Some(path) = self.preference_path() else {
            return;
        };
        let result = read(&path).and_then(|data| {
            if let Some(data) = data {
                self.install_preferences(data)?;
            }
            Ok(())
        });
        self.ui.preferences.read_only = result.is_err();
        if let Err(error) = result {
            self.msg = error;
        }
    }

    fn install_preferences(&mut self, data: Settings) -> Result<(), String> {
        let before = std::mem::take(&mut self.ui.bindings.aliases);
        for (command, name, ctrl) in data.keys {
            let choice = COMMANDS.iter().position(|v| v.0 == command);
            if let Some(i) = choice
                && let Some(key) = K::from_name(&name)
                && !self.ui.bindings.aliases.iter().any(|a| a.2 == i)
                && self.bind(i, key, ctrl)
            {
                continue;
            }
            self.ui.bindings.aliases = before;
            return Err("Check saved shortcuts in preferences.json".into());
        }
        self.ui.preferences.hidden = data.hidden;
        Ok(())
    }

    pub(super) fn submit_preferences(&mut self, close: bool) {
        let prefs = &mut self.ui.preferences;
        let Some(draft) = prefs.draft.clone() else {
            return;
        };
        if prefs.read_only {
            prefs.notice = BAD.into();
            return;
        }
        prefs.saving = true;
        prefs.notice = "◐ Saving preferences…".into();
        let keys = self.ui.bindings.aliases != draft.aliases;
        let changed = keys || prefs.hidden != draft.hidden;
        let history = self.ui.history.clone();
        let path = self.preference_path().filter(|_| changed);
        let work = move || draft.save(history, path.as_deref());
        let done = move |p: &mut Player, r| p.finish_preferences(r, close);
        let result = self.schedule(Kind::Preferences, work, done);
        if let Err(e) = result {
            self.finish_preferences(Err(e), false);
        }
    }

    fn finish_preferences(&mut self, saved: Saved, close: bool) {
        let prefs = &mut self.ui.preferences;
        prefs.saving = false;
        let draft = match saved {
            Err(error) => {
                prefs.notice = format!("✕ {error}");
                self.note_result(false, error);
                return;
            }
            Ok(draft) => draft,
        };
        prefs.notice = "✓ Preferences saved".into();

        prefs.hidden = draft.hidden.clone();
        self.ui.bindings.aliases = draft.aliases.clone();
        self.note_result(true, "Preferences saved".into());
        self.publish_preferences(&draft);
        if close {
            self.preference(Change::Close);
        }
    }

    fn publish_preferences(&mut self, draft: &Draft) {
        if draft.card != self.ui.history.card {
            self.ui.picture.reset_frame();
            self.ui.generation = self.ui.generation.wrapping_add(1);
        }
        let change_output = draft.channels != self.ui.history.channels;
        draft.copy_settings(&mut self.ui.history);
        if change_output {
            self.output(self.device.clone(), draft.channels);
            self.ui.history.channels = self.audio.wanted();
        }
        if draft.recent != self.ui.history.keep {
            self.change_recent(draft.recent);
        }
        if draft.recovery != self.ui.session.enabled() {
            self.session_toggle();
        }
    }
}

impl Draft {
    fn copy_settings(&self, h: &mut History) {
        (h.skip, h.card) = (self.skip, self.card);
        (h.look, h.size) = (self.look, self.size);
        (h.accent, h.channels) = (self.accent, self.channels);
    }

    fn save(self, mut history: History, path: Option<&Path>) -> Saved {
        let old = history.clone();
        self.copy_settings(&mut history);
        history
            .save()
            .map_err(|e| format!("Settings not saved · {e}"))?;
        if let Some(path) = path
            && let Err(e) = self.write_aliases(path)
        {
            let _ = old.save();
            return Err(format!("Toolbar and shortcuts not saved · {e}"));
        }
        Ok(self)
    }

    fn write_aliases(&self, path: &Path) -> io::Result<()> {
        // Recheck the target after opening the dialog to catch external damage.
        read(path).map_err(io::Error::other)?;
        let keys = self
            .aliases
            .iter()
            .map(|&(k, c, i)| (COMMANDS[i].0.into(), k.name(), c));
        let data = Settings {
            keys: keys.collect(),
            hidden: self.hidden.clone(),
        };
        let json = serde_json::to_string_pretty(&data);
        let text = json.map_err(io::Error::other)?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        files::atomic(path, &text)
    }
}

#[test]
fn damaged_or_incomplete_profiles_survive_a_save_attempt() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("preferences.json");
    assert!(read(&path).unwrap().is_none());
    for bytes in [
        b"\xff".as_slice(),
        br#"{"hidden":[]}"#,
        br#"{"hidden":[],"keys":[],"future":true}"#,
        br#"{"hidden":["unknown"],"keys":[]}"#,
    ] {
        fs::write(&path, bytes).unwrap();
        assert!(read(&path).is_err());
        assert!(Draft::default().write_aliases(&path).is_err());
        assert_eq!(fs::read(&path).unwrap(), bytes);
    }
}
