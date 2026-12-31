//! Save only toolbar choices and aliases, separate from bindings.txt.

use super::*;
use bindings::COMMANDS;

#[derive(serde::Serialize, serde::Deserialize)]
struct Settings {
    hidden: Vec<String>,
    keys: Vec<(String, String, bool)>,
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
        let Ok(text) = read_text(&path, 32 << 10) else {
            return;
        };
        let Ok(data) = serde_json::from_str::<Settings>(&text) else {
            self.msg = "Could not read preferences.json".into();
            return;
        };
        self.ui.preferences.hidden = data.hidden;
        self.ui.bindings.aliases.clear();
        for (command, name, ctrl) in data.keys {
            let choice = COMMANDS.iter().position(|v| v.0 == command);
            if let Some(i) = choice
                && let Some(key) = K::from_name(&name)
                && !self.bind(i, key, ctrl)
            {
                self.msg = format!("Shortcut conflict · {command}");
            }
        }
    }

    pub(super) fn save_preferences(&mut self) {
        let Some(path) = self.preference_path() else {
            return;
        };
        let keys = self
            .ui
            .bindings
            .aliases
            .iter()
            .map(|&(k, c, i)| (COMMANDS[i].0.into(), k.name(), c));
        let data = Settings {
            keys: keys.collect(),
            hidden: self.ui.preferences.hidden.clone(),
        };
        let result = serde_json::to_string_pretty(&data)
            .map_err(std::io::Error::other)
            .and_then(|s| {
                if let Some(dir) = path.parent() {
                    fs::create_dir_all(dir)?;
                }
                files::atomic(&path, &s)
            });
        if let Err(error) = result {
            self.msg = format!("Could not save preferences · {error}");
        }
    }
}
