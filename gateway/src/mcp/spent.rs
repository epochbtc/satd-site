//! The challenge nonces already turned into tokens.
//!
//! A challenge is good for one token. Its nonce is kept until its block is
//! too far below the tip for the challenge to be accepted at all
//! ([`CHALLENGE_BLOCKS`]), so the table holds at most about a day of mints.
//! It is kept in a file in the data directory too, so a restart does not
//! let a used solution be spent again: one line per nonce, appended and
//! synced to disk before its token is issued, and rewritten (synced, then
//! renamed into place) when the tip prunes it. A nonce names nobody.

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
    /// Each network's highest tip, as pruned against: kept in
    /// `mcp-highest` beside the spent file, so a restart while a reorg holds
    /// the tip lower does not reopen a challenge whose nonce was pruned.
    highest: Mutex<HashMap<String, u64>>,
    highest_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Spend {
    /// Recorded now.
    Recorded,
    /// Already spent.
    Spent,
    /// It could not be written to disk, so it is not recorded: no token
    /// may be issued for it now.
    Unwritten,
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
            highest: Mutex::new(HashMap::new()),
            highest_file: None,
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
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                // Created now, and its directory entry synced, so a spend
                // appended later survives a crash.
                std::fs::File::create(&file)?.sync_all()?;
                sync_dir(dir)?;
            }
            Err(e) => return Err(e),
        }
        let highest_file = dir.join("mcp-highest");
        let mut highest = HashMap::new();
        match std::fs::read_to_string(&highest_file) {
            Ok(text) => {
                for line in text.lines() {
                    if let Some((network, height)) = line.split_once(' ')
                        && satd_site_pow::valid_network(network)
                        && let Ok(height) = height.parse::<u64>()
                    {
                        highest.insert(network.to_owned(), height);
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
            highest: Mutex::new(highest),
            highest_file: Some(highest_file),
        })
    }

    /// `network`'s highest tip as recorded (0 if none): what its nonces are
    /// pruned against.
    pub fn highest(&self, network: &str) -> u64 {
        self.highest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(network)
            .copied()
            .unwrap_or(0)
    }

    /// Record `network`'s tip if it is higher than its recorded highest,
    /// synced to disk before it counts. Blocking.
    pub fn raise(&self, network: &str, height: u64) {
        let mut highest = self
            .highest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if highest.get(network).is_some_and(|h| *h >= height) {
            return;
        }
        if let Some(file) = &self.highest_file {
            let mut text = format!("{network} {height}\n");
            for (n, h) in highest.iter().filter(|(n, _)| *n != network) {
                text.push_str(&format!("{n} {h}\n"));
            }
            if let Err(e) = write_synced(file, &text) {
                // Not raised: pruning stays at the last height on disk.
                tracing::warn!(error = %e, "MCP mint: highest tip not written to its file");
                return;
            }
        }
        highest.insert(network.to_owned(), height);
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
                .and_then(|mut f| {
                    f.write_all(line.as_bytes())?;
                    f.sync_data()
                });
            if let Err(e) = written {
                // Not durable, so not spent: a restart could forget it and
                // let the solution mint again. The client may try again.
                tracing::warn!(error = %e, "MCP mint: spent nonce not written to its file");
                entries.remove(&nonce);
                return Spend::Unwritten;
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
        let written = write_synced(file, &text);
        if let Err(e) = written {
            tracing::warn!(error = %e, "MCP mint: spent nonces' file not rewritten");
        }
    }
}

/// Replace `file` with `text`: written to a temporary file, synced, renamed
/// into place, and the directory synced.
fn write_synced(file: &Path, text: &str) -> std::io::Result<()> {
    let tmp = file.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(text.as_bytes())?;
    f.sync_all()?;
    std::fs::rename(&tmp, file)?;
    match file.parent() {
        Some(dir) => sync_dir(dir),
        None => Ok(()),
    }
}

/// Sync a directory, so a file created or renamed in it stays after a
/// crash.
fn sync_dir(dir: &Path) -> std::io::Result<()> {
    std::fs::File::open(dir)?.sync_all()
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
    fn the_highest_tip_only_rises_and_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let s = Spent::open(dir.path()).unwrap();
        assert_eq!(s.highest("main"), 0);
        s.raise("main", 300);
        s.raise("signet", 50);
        s.raise("main", 290);
        assert_eq!(s.highest("main"), 300);
        drop(s);
        let s = Spent::open(dir.path()).unwrap();
        assert_eq!((s.highest("main"), s.highest("signet")), (300, 50));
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
