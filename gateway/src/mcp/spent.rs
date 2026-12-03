//! The challenge nonces already turned into tokens.
//!
//! A challenge is good for one token. Its nonce is kept until its block is
//! too far below the tip for the challenge to be accepted at all
//! ([`CHALLENGE_BLOCKS`]), so the table holds at most about a day of mints.
//! With a data directory it is kept in a file too, so a restart does not
//! let a used solution be spent again: one line per nonce, appended as it
//! is spent and rewritten when the tip prunes it. A nonce names nobody.

use std::collections::HashMap;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use satd_site_pow::NONCE_LEN;

use super::mint::{CHALLENGE_BLOCKS, decode_hex, encode_hex};

/// Blocks kept past the challenge window, so a reorg that lowers the tip
/// a little cannot bring a pruned challenge back within it.
const MARGIN: u64 = 12;

/// The most nonces held. Past it the mint refuses until the tip prunes
/// some: the global mint limit keeps far below it.
pub const SPENT_MAX: usize = 500_000;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    network: String,
    height: u64,
}

#[derive(Debug)]
pub struct Spent {
    inner: Mutex<HashMap<[u8; NONCE_LEN], Entry>>,
    file: Option<PathBuf>,
    max: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spend {
    /// Recorded now.
    Recorded,
    /// Already spent.
    Spent,
    /// The table is full.
    Full,
}

impl Spent {
    /// An empty table kept in memory only.
    pub fn in_memory() -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
            file: None,
            max: SPENT_MAX,
        }
    }

    /// The table kept in `dir/mcp-spent`, read back if it exists. A line
    /// that cannot be read is dropped.
    pub fn open(dir: &Path) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let file = dir.join("mcp-spent");
        let mut entries = HashMap::new();
        match std::fs::read_to_string(&file) {
            Ok(text) => {
                for line in text.lines() {
                    let mut parts = line.split(' ');
                    let (Some(network), Some(height), Some(nonce), None) =
                        (parts.next(), parts.next(), parts.next(), parts.next())
                    else {
                        continue;
                    };
                    let (Ok(height), Some(nonce)) = (
                        height.parse::<u64>(),
                        decode_hex(nonce).and_then(|n| <[u8; NONCE_LEN]>::try_from(n).ok()),
                    ) else {
                        continue;
                    };
                    if satd_site_pow::valid_network(network) {
                        entries.insert(
                            nonce,
                            Entry {
                                network: network.to_owned(),
                                height,
                            },
                        );
                    }
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        Ok(Self {
            inner: Mutex::new(entries),
            file: Some(file),
            max: SPENT_MAX,
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<[u8; NONCE_LEN], Entry>> {
        self.inner
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    pub fn contains(&self, nonce: &[u8; NONCE_LEN]) -> bool {
        self.lock().contains_key(nonce)
    }

    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Record a nonce as spent, unless it already is. Blocking: it may
    /// append to the file.
    pub fn spend(&self, nonce: [u8; NONCE_LEN], network: &str, height: u64) -> Spend {
        let mut entries = self.lock();
        if entries.contains_key(&nonce) {
            return Spend::Spent;
        }
        if entries.len() >= self.max {
            return Spend::Full;
        }
        entries.insert(
            nonce,
            Entry {
                network: network.to_owned(),
                height,
            },
        );
        if let Some(file) = &self.file {
            let line = format!("{network} {height} {}\n", encode_hex(&nonce));
            let written = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(file)
                .and_then(|mut f| f.write_all(line.as_bytes()));
            if let Err(e) = written {
                // Still spent in memory: only a restart could forget it.
                tracing::warn!(error = %e, "MCP mint: spent nonce not written to its file");
            }
        }
        Spend::Recorded
    }

    /// Drop `network`'s nonces whose challenges can no longer be accepted
    /// at `tip_height`. Blocking: it rewrites the file when it drops any.
    pub fn prune(&self, network: &str, tip_height: u64) {
        let mut entries = self.lock();
        let before = entries.len();
        entries.retain(|_, e| {
            e.network != network || e.height.saturating_add(CHALLENGE_BLOCKS + MARGIN) >= tip_height
        });
        if entries.len() == before {
            return;
        }
        let Some(file) = &self.file else {
            return;
        };
        let mut text = String::with_capacity(entries.len() * 48);
        for (nonce, e) in entries.iter() {
            text.push_str(&format!(
                "{} {} {}\n",
                e.network,
                e.height,
                encode_hex(nonce)
            ));
        }
        let tmp = file.with_extension("tmp");
        let written = std::fs::write(&tmp, text).and_then(|()| std::fs::rename(&tmp, file));
        if let Err(e) = written {
            tracing::warn!(error = %e, "MCP mint: spent nonces' file not rewritten");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nonce_is_spent_once_and_pruned_once_its_window_is_past() {
        let s = Spent::in_memory();
        assert_eq!(s.spend([1; 16], "main", 100), Spend::Recorded);
        assert_eq!(s.spend([1; 16], "main", 100), Spend::Spent);
        assert_eq!(s.spend([2; 16], "signet", 100), Spend::Recorded);
        assert!(s.contains(&[1; 16]));
        // Still within the window and its margin.
        s.prune("main", 100 + CHALLENGE_BLOCKS + MARGIN);
        assert!(s.contains(&[1; 16]));
        s.prune("main", 100 + CHALLENGE_BLOCKS + MARGIN + 1);
        assert!(!s.contains(&[1; 16]));
        // Another network's tip prunes only its own.
        assert!(s.contains(&[2; 16]));
    }

    #[test]
    fn a_full_table_refuses() {
        let mut s = Spent::in_memory();
        s.max = 1;
        assert_eq!(s.spend([1; 16], "main", 1), Spend::Recorded);
        assert_eq!(s.spend([2; 16], "main", 1), Spend::Full);
    }

    #[test]
    fn the_file_survives_a_restart_and_is_rewritten_when_pruned() {
        let dir = tempfile::tempdir().unwrap();
        let s = Spent::open(dir.path()).unwrap();
        assert!(s.is_empty());
        s.spend([1; 16], "main", 100);
        s.spend([2; 16], "main", 900);
        drop(s);
        let mut text = std::fs::read_to_string(dir.path().join("mcp-spent")).unwrap();
        text.push_str("garbage line\nmain x 00\n");
        std::fs::write(dir.path().join("mcp-spent"), text).unwrap();
        let s = Spent::open(dir.path()).unwrap();
        assert_eq!(s.len(), 2);
        assert_eq!(s.spend([1; 16], "main", 100), Spend::Spent);
        s.prune("main", 900);
        let s = Spent::open(dir.path()).unwrap();
        assert_eq!(s.len(), 1);
        assert!(s.contains(&[2; 16]));
    }
}
