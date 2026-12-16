use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// A single `#` comment annotation attached to a terminal selection.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TerminalNote {
    pub id: String,
    pub timestamp: String,
    pub session_id: String,
    pub selection: String,
    pub comment: String,
    pub comment_lines: Vec<String>,
}

/// Persists terminal selection `#` notes to `<data_dir>/notes/terminal-notes.md` and `notes.json`.
#[derive(Clone)]
pub struct NotesStore {
    notes_dir: PathBuf,
    md_path: PathBuf,
    json_path: PathBuf,
    notes: Arc<Mutex<Vec<TerminalNote>>>,
}

impl NotesStore {
    /// Creates or loads a `NotesStore` rooted at `data_dir`.
    pub fn new(data_dir: PathBuf) -> Self {
        let notes_dir = data_dir.join("notes");
        let md_path = notes_dir.join("terminal-notes.md");
        let json_path = notes_dir.join("notes.json");
        let existing = load_existing_notes(&json_path);
        Self {
            notes_dir,
            md_path,
            json_path,
            notes: Arc::new(Mutex::new(existing)),
        }
    }

    /// Returns the `file://` URI to the Markdown notes log.
    pub fn notes_file_uri(&self) -> String {
        path_to_file_uri(&self.md_path)
    }

    /// Appends a new note to both `notes.json` and `terminal-notes.md`.
    pub fn add_note(
        &self,
        session_id: &str,
        selection: &str,
        comment: &str,
    ) -> Result<(TerminalNote, String)> {
        fs::create_dir_all(&self.notes_dir)
            .with_context(|| format!("failed to create notes dir {}", self.notes_dir.display()))?;

        let comment_trimmed = comment.trim().to_string();
        let comment_lines: Vec<String> = comment_trimmed
            .lines()
            .map(str::trim_end)
            .filter(|l| !l.trim().is_empty())
            .map(|l| {
                if l.starts_with('#') {
                    l.to_string()
                } else {
                    format!("# {l}")
                }
            })
            .collect();

        let note = TerminalNote {
            id: Uuid::new_v4().simple().to_string()[..12].to_string(),
            timestamp: format_iso_utc_now(),
            session_id: session_id.to_string(),
            selection: selection.trim_end().to_string(),
            comment: comment_trimmed,
            comment_lines: comment_lines.clone(),
        };

        {
            let mut guard = self
                .notes
                .lock()
                .map_err(|_| anyhow::anyhow!("notes lock poisoned"))?;
            guard.push(note.clone());
            let json_bytes = serde_json::to_vec_pretty(&*guard)?;
            fs::write(&self.json_path, json_bytes)?;
        }

        let is_new_md = !self.md_path.exists();
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.md_path)
            .with_context(|| format!("failed to open {}", self.md_path.display()))?;

        if is_new_md {
            writeln!(file, "# Antigravity Terminal Notes\n")?;
        }
        writeln!(file, "## [{}] `{}`", note.timestamp, note.session_id)?;
        for line in &comment_lines {
            writeln!(file, "{line}")?;
        }
        if !note.selection.is_empty() {
            writeln!(file, "\n```text\n{}\n```", note.selection)?;
        }
        writeln!(file)?;

        Ok((note, self.notes_file_uri()))
    }

    /// Lists recorded notes (optionally filtered by `session_id`), newest last up to `limit`.
    pub fn list_notes(&self, session_id: Option<&str>, limit: usize) -> (Vec<TerminalNote>, String) {
        let guard = match self.notes.lock() {
            Ok(g) => g,
            Err(_) => return (Vec::new(), self.notes_file_uri()),
        };
        let filtered: Vec<TerminalNote> = guard
            .iter()
            .filter(|n| session_id.map_or(true, |sid| n.session_id == sid))
            .cloned()
            .collect();
        let start = filtered.len().saturating_sub(limit.max(1));
        (filtered[start..].to_vec(), self.notes_file_uri())
    }
}

fn load_existing_notes(path: &Path) -> Vec<TerminalNote> {
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<TerminalNote>>(&raw).unwrap_or_default()
}

fn path_to_file_uri(path: &Path) -> String {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|d| d.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    let s = abs.to_string_lossy().replace('\\', "/");
    let encoded = s.replace(' ', "%20");
    if encoded.starts_with('/') {
        format!("file://{encoded}")
    } else {
        format!("file:///{encoded}")
    }
}

fn format_iso_utc_now() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    // Civil-from-days algorithm (Howard Hinnant) for compact dependency-free ISO-8601 UTC.
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    format!("{year:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}Z")
}
