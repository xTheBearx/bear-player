// Repair recordings, preview HEVC interpretations and report verification.
use bear_player::repair_with_depth;
use bear_player::{RepairDepth, RepairOptions, RepairResult, preview_repair};
use serde_json::json;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use tempfile::NamedTempFile;

fn lossy(p: &Path) -> std::borrow::Cow<'_, str> {
    p.to_string_lossy()
}

fn usage() -> ! {
    eprintln!("Usage: repair [--json] [--depth MODE] BAD [HEALTHY] OUTPUT");
    eprintln!("       repair [--json] [--depth MODE] --batch DIR BAD...");
    eprintln!("       repair --preview BAD PAIR.ppm");
    eprintln!("MODE is auto, 8, 10 or both");
    eprintln!("Advanced: --override 8|10 --confirm-override");
    eprintln!("Overriding metadata can produce wrong colours or bad video.");
    std::process::exit(2)
}

#[derive(Default)]
struct Command {
    mode: RepairDepth,
    json: bool,
    folder: Option<PathBuf>,
    preview: bool,
}

fn mode(list: &mut std::env::ArgsOs, advanced: bool) -> RepairDepth {
    match (
        list.next().and_then(|s| s.into_string().ok()).as_deref(),
        advanced,
    ) {
        (Some("auto"), false) => RepairDepth::Auto,
        (Some("8"), false) => RepairDepth::Eight,
        (Some("10"), false) => RepairDepth::Ten,
        (Some("both"), false) => RepairDepth::Both,
        (Some("8"), true) => RepairDepth::ForceEight,
        (Some("10"), true) => RepairDepth::ForceTen,
        _ => usage(),
    }
}

type Parsed = (Command, Vec<PathBuf>);
fn parse() -> Parsed {
    let mut args = std::env::args_os();
    args.next();
    let mut cmd = Command::default();
    let mut confirmed = false;
    let mut chosen = false;
    while let Some(arg) = args.next() {
        match arg.to_str() {
            Some("--json") => cmd.json = true,
            Some("--preview") if !chosen => cmd.preview = true,
            Some("--confirm-override") => confirmed = true,
            Some("--batch") if cmd.folder.is_none() => {
                let folder = args.next().unwrap_or_else(|| usage());
                cmd.folder = Some(folder.into());
            }
            Some("--depth" | "--override") if !chosen && !cmd.preview => {
                cmd.mode = mode(&mut args, arg == "--override");
                chosen = true;
            }
            Some("--") => return cmd.rest(confirmed, args),
            Some(s) if s.starts_with("--") => usage(),
            _ => {
                let files = std::iter::once(arg).chain(args);
                return cmd.rest(confirmed, files);
            }
        }
    }
    usage()
}

fn report(text: String) {
    if std::env::var_os("BEAR_VERBOSE").is_some() {
        eprintln!("{text}")
    }
}

impl Command {
    fn rest<I>(self, confirmed: bool, files: I) -> Parsed
    where
        I: Iterator<Item = OsString>,
    {
        use RepairDepth::{ForceEight, ForceTen};
        let forced = matches!(self.mode, ForceEight | ForceTen);
        let conflict = self.preview && (self.json || self.folder.is_some());
        if forced != confirmed || conflict {
            usage()
        }
        if forced {
            eprintln!("Warning: overriding HEVC metadata may distort video.");
        }
        (self, files.map(Into::into).collect())
    }

    fn options(&self) -> RepairOptions<'_> {
        RepairOptions {
            depth: self.mode,
            cancel: Default::default(),
            report: &report,
        }
    }

    fn repair(&self, bad: &Path, good: Option<&Path>, out: &Path) -> bool {
        let run = || repair_with_depth(bad, good, out, self.options());
        let failed = |_| Err("Repair failed".into());
        let result = std::panic::catch_unwind(run).unwrap_or_else(failed);
        self.print(bad, &result);
        result.is_ok()
    }

    fn print(&self, bad: &Path, result: &Result<RepairResult, String>) {
        if self.json {
            let mut data = match result {
                Ok(done) => json!({
                    "output": done.path.to_string_lossy(),
                    "alternate": done.alternate.as_deref().map(lossy),
                    "confidence": done.confidence.label(),
                    "evidence": done.evidence,
                    "uncertain": done.uncertain,
                    "can_compare": done.can_compare,
                    "discarded_bytes": done.discarded_bytes,
                    "verification": done.stats,
                    "summary": done.text,
                }),
                Err(e) => json!({"error":e}),
            };
            data["input"] = json!(bad.to_string_lossy());
            println!("{data}");
        } else {
            match result {
                Ok(done) => println!("{}", done.report()),
                Err(e) => println!("{} · {e}", bad.display()),
            }
        }
    }

    fn run(&self, files: &[PathBuf]) -> bool {
        if let Some(folder) = &self.folder {
            if files.is_empty() || !folder.is_dir() {
                usage();
            }
            let mut success = true;
            for path in files {
                let out = destination(folder, path);
                success &= self.repair(path, None, &out);
            }
            return success;
        }
        match files {
            [bad, out] if self.preview => {
                let result = preview_repair(bad, self.options());
                let saved = result.and_then(|p| write_pair(out, p));
                if let Err(e) = saved {
                    eprintln!("{e}");
                    return false;
                }
                true
            }
            [bad, out] => self.repair(bad, None, out),
            [bad, good, out] if !self.preview => {
                let reference = Some(good.as_path());
                self.repair(bad, reference, out)
            }
            _ => usage(),
        }
    }
}

fn destination(folder: &Path, bad: &Path) -> PathBuf {
    let stem = bad.file_stem().unwrap_or_default();
    let ext = bad.extension().unwrap_or_default();
    let mut name = stem.to_owned();
    name.push(" (repaired).");
    name.push(ext);
    folder.join(name)
}

fn write_pair(out: &Path, p: bear_player::RepairPreview) -> Result<(), String> {
    let folder = out.parent().filter(|p| !p.as_os_str().is_empty());
    let folder = folder.unwrap_or(Path::new("."));
    let mut file = NamedTempFile::new_in(folder).map_err(|e| e.to_string())?;
    let header = format!("P6\n{} {}\n255\n", p.width * 2, p.height);
    file.write_all(header.as_bytes())
        .map_err(|e| e.to_string())?;
    let rows = p.eight.chunks_exact(3 * p.width);
    for (left, right) in rows.zip(p.ten.chunks_exact(3 * p.width)) {
        file.write_all(left).map_err(|e| e.to_string())?;
        file.write_all(right).map_err(|e| e.to_string())?;
    }
    file.persist_noclobber(out).map_err(|e| e.to_string())?;
    Ok(())
}

fn main() -> ExitCode {
    let (command, files) = parse();
    if command.run(&files) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}
