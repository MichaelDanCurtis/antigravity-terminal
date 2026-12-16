use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

/// Zero-token local shell history store combining `~/.zsh_history`, `~/.bash_history`,
/// and in-memory commands executed during the current MCP server lifetime.
#[derive(Clone)]
pub struct HistoryStore {
    disk_commands: Vec<String>,
    session_commands: Arc<Mutex<Vec<String>>>,
}

impl HistoryStore {
    /// Loads local shell history from `$HOME` without invoking any model.
    pub fn load_default() -> Self {
        let mut disk_commands = Vec::new();
        if let Ok(home) = std::env::var("HOME") {
            let home_path = Path::new(&home);
            load_zsh_history(&home_path.join(".zsh_history"), &mut disk_commands);
            load_plain_history(&home_path.join(".bash_history"), &mut disk_commands);
        }
        Self {
            disk_commands,
            session_commands: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Creates an empty `HistoryStore` (useful for isolated tests).
    pub fn empty() -> Self {
        Self {
            disk_commands: Vec::new(),
            session_commands: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// Records a command executed or accepted in a session.
    pub fn record(&self, command: &str) {
        let trimmed = command.trim();
        if trimmed.is_empty() || trimmed.contains('\n') {
            return;
        }
        if let Ok(mut guard) = self.session_commands.lock() {
            guard.push(trimmed.to_string());
            if guard.len() > 500 {
                let drop_count = guard.len() - 500;
                guard.drain(0..drop_count);
            }
        }
    }

    /// Searches commands most-recent-first, deduplicated, preferring prefix matches then token matches.
    pub fn search(&self, query: &str, limit: usize) -> Vec<String> {
        let max_items = limit.clamp(1, 100);
        let q = query.trim().to_ascii_lowercase();
        let tokens: Vec<&str> = q.split_whitespace().collect();

        let session_snapshot = self
            .session_commands
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();

        let mut seen = HashSet::new();
        let mut prefix_matches = Vec::new();
        let mut token_matches = Vec::new();

        for cmd in session_snapshot
            .iter()
            .rev()
            .chain(self.disk_commands.iter().rev())
        {
            if !seen.insert(cmd.as_str()) {
                continue;
            }
            if tokens.is_empty() {
                prefix_matches.push(cmd.clone());
                if prefix_matches.len() >= max_items {
                    break;
                }
                continue;
            }
            let lower = cmd.to_ascii_lowercase();
            if lower.starts_with(&q) {
                prefix_matches.push(cmd.clone());
            } else if tokens.iter().all(|t| lower.contains(t)) {
                token_matches.push(cmd.clone());
            }
            if prefix_matches.len() >= max_items {
                break;
            }
        }

        if prefix_matches.len() < max_items {
            let needed = max_items - prefix_matches.len();
            prefix_matches.extend(token_matches.into_iter().take(needed));
        }
        prefix_matches
    }
}

fn load_zsh_history(path: &Path, out: &mut Vec<String>) {
    let Ok(bytes) = fs::read(path) else {
        return;
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut pending = String::new();
    for raw_line in text.lines() {
        let mut line = raw_line;
        if pending.is_empty() {
            // Strip zsh extended history prefix `: 1700000000:0;cmd`.
            if line.starts_with(": ") {
                if let Some((_, rest)) = line.split_once(';') {
                    line = rest;
                }
            }
        }
        if let Some(stripped) = line.strip_suffix('\\') {
            if !pending.is_empty() {
                pending.push(' ');
            }
            pending.push_str(stripped);
            continue;
        }
        if !pending.is_empty() {
            pending.push(' ');
            pending.push_str(line);
            let cmd = pending.trim().to_string();
            pending.clear();
            if !cmd.is_empty() {
                out.push(cmd);
            }
        } else {
            let cmd = line.trim();
            if !cmd.is_empty() {
                out.push(cmd.to_string());
            }
        }
    }
    if out.len() > 4000 {
        let drop_count = out.len() - 4000;
        out.drain(0..drop_count);
    }
}

fn load_plain_history(path: &Path, out: &mut Vec<String>) {
    let Ok(bytes) = fs::read(path) else {
        return;
    };
    let text = String::from_utf8_lossy(&bytes);
    for line in text.lines() {
        let trimmed = line.trim();
        if !trimmed.is_empty() && !trimmed.starts_with('#') {
            out.push(trimmed.to_string());
        }
    }
}
