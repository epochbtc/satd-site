//! The proof of work behind satd-site's MCP tokens.
//!
//! The gateway hands out a **challenge**: a random nonce, the network's tip
//! height and hash when it was issued, and the work asked for, under the
//! gateway's HMAC key. The client finds a **counter** whose Argon2id hash
//! over the challenge meets the challenge's difficulty, and sends the two
//! back for a token. Nothing here needs the key: the solvers (the
//! command-line `satd-mcp-solve` and the browser's WebAssembly build) only
//! read a challenge, and the gateway checks its MAC itself.
//!
//! # The challenge
//!
//! Its text form is unpadded base64url (RFC 4648 §5) of these bytes, every
//! integer big-endian:
//!
//! | Bytes | Field |
//! |---|---|
//! | 1 | format version, 1 |
//! | 1 | length of the network's name, 1 to 16 |
//! | n | the network's name, as the site's URLs give it (`main`, `signet`, ...) |
//! | 8 | the tip's height when the challenge was issued |
//! | 32 | the tip's hash, the bytes of the hex the node shows |
//! | 16 | a random nonce |
//! | 4 | Argon2id memory, in KiB |
//! | 4 | Argon2id iterations (time cost) |
//! | 8 | difficulty: the expected number of hashes to find a solution |
//! | 32 | the gateway's MAC over everything above |
//!
//! # The work
//!
//! For a counter `c`, the hash is Argon2id (version 0x13, one lane, a
//! 32-byte output) with the counter's 8 big-endian bytes as the password
//! and the challenge's whole decoded bytes, MAC included, as the salt. A
//! counter solves the challenge when the hash's first 8 bytes, read as a
//! big-endian integer, are at most `u64::MAX / difficulty`: each try
//! succeeds with probability `1 / difficulty`, so `difficulty` is the
//! expected number of hashes. Any counter that meets the target is a
//! solution; the solvers count up from zero.

use std::fmt;

use argon2::{Algorithm, Argon2, Block, Params, Version};
use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;

/// The challenge format's version.
pub const VERSION: u8 = 1;
pub const NONCE_LEN: usize = 16;
pub const MAC_LEN: usize = 32;
pub const HASH_LEN: usize = 32;
/// The longest network name a challenge carries.
pub const NETWORK_MAX: usize = 16;
/// Argon2id's memory bounds a challenge may ask for, in KiB: Argon2's own
/// minimum, and 1 GiB, past which no browser would run it.
pub const MEMORY_KIB_MIN: u32 = 8;
pub const MEMORY_KIB_MAX: u32 = 1 << 20;
pub const ITERATIONS_MAX: u32 = 64;
/// The largest difficulty a challenge may ask for: 2^40 hashes, centuries
/// of one core at any memory, so far past any sensible setting that a
/// challenge asking more is a mistake or an attack on its solver.
pub const DIFFICULTY_MAX: u64 = 1 << 40;
/// The longest challenge text accepted: far above any valid one, so a
/// solver or the gateway never decodes an unbounded input.
pub const TEXT_MAX: usize = 256;

/// What a challenge asks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Work {
    /// Argon2id memory, KiB.
    pub memory_kib: u32,
    /// Argon2id iterations.
    pub iterations: u32,
    /// The expected number of hashes to find a solution. At least 1.
    pub difficulty: u64,
}

impl Work {
    /// Whether the parameters are in bounds.
    pub fn check(&self) -> Result<(), FormatError> {
        if !(MEMORY_KIB_MIN..=MEMORY_KIB_MAX).contains(&self.memory_kib) {
            return Err(FormatError::Work("memory out of bounds"));
        }
        if !(1..=ITERATIONS_MAX).contains(&self.iterations) {
            return Err(FormatError::Work("iterations out of bounds"));
        }
        if self.difficulty == 0 {
            return Err(FormatError::Work("difficulty is zero"));
        }
        if self.difficulty > DIFFICULTY_MAX {
            return Err(FormatError::Work("difficulty above 2^40"));
        }
        Ok(())
    }

    /// The largest hash prefix that solves.
    pub fn target(&self) -> u64 {
        u64::MAX / self.difficulty.max(1)
    }

    /// Whether `hash` meets this work's target.
    pub fn meets(&self, hash: &[u8; HASH_LEN]) -> bool {
        let mut prefix = [0u8; 8];
        prefix.copy_from_slice(&hash[..8]);
        u64::from_be_bytes(prefix) <= self.target()
    }

    fn argon2(&self) -> Result<Argon2<'static>, FormatError> {
        self.check()?;
        let params = Params::new(self.memory_kib, self.iterations, 1, Some(HASH_LEN))
            .map_err(|_| FormatError::Work("Argon2 refuses these parameters"))?;
        Ok(Argon2::new(Algorithm::Argon2id, Version::V0x13, params))
    }
}

/// A challenge's fields, without its MAC.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Challenge {
    pub network: String,
    pub height: u64,
    pub block_hash: [u8; 32],
    pub nonce: [u8; NONCE_LEN],
    pub work: Work,
}

/// Whether `name` can be a network's name in a challenge: 1 to 16 lowercase
/// ASCII letters and digits.
pub fn valid_network(name: &str) -> bool {
    (1..=NETWORK_MAX).contains(&name.len())
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

impl Challenge {
    /// The bytes the MAC covers.
    pub fn body(&self) -> Vec<u8> {
        let mut out = Vec::with_capacity(1 + 1 + self.network.len() + 8 + 32 + 16 + 4 + 4 + 8);
        out.push(VERSION);
        // A name over 255 bytes cannot be written; `encode` callers pass
        // names `valid_network` accepts, and `decode` refuses the rest.
        out.push(u8::try_from(self.network.len()).unwrap_or(u8::MAX));
        out.extend_from_slice(self.network.as_bytes());
        out.extend_from_slice(&self.height.to_be_bytes());
        out.extend_from_slice(&self.block_hash);
        out.extend_from_slice(&self.nonce);
        out.extend_from_slice(&self.work.memory_kib.to_be_bytes());
        out.extend_from_slice(&self.work.iterations.to_be_bytes());
        out.extend_from_slice(&self.work.difficulty.to_be_bytes());
        out
    }

    /// The text form, with `mac` over [`Challenge::body`] appended.
    pub fn encode(&self, mac: &[u8; MAC_LEN]) -> String {
        let mut bytes = self.body();
        bytes.extend_from_slice(mac);
        B64.encode(bytes)
    }
}

/// A challenge as received: its fields, its MAC, and the bytes both came
/// from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Signed {
    pub challenge: Challenge,
    pub mac: [u8; MAC_LEN],
    bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FormatError {
    /// Not base64url, or longer than [`TEXT_MAX`].
    Encoding,
    /// Too short or too long for its fields.
    Length,
    /// A format version this code does not know.
    Version(u8),
    /// The network's name is not one a challenge can carry.
    Network,
    /// The work asked for is out of bounds.
    Work(&'static str),
}

impl fmt::Display for FormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FormatError::Encoding => f.write_str("not a challenge: bad encoding"),
            FormatError::Length => f.write_str("not a challenge: wrong length"),
            FormatError::Version(v) => write!(f, "challenge format {v} is not supported"),
            FormatError::Network => f.write_str("not a challenge: bad network name"),
            FormatError::Work(why) => write!(f, "challenge work: {why}"),
        }
    }
}

impl std::error::Error for FormatError {}

struct Reader<'a> {
    bytes: &'a [u8],
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], FormatError> {
        if self.bytes.len() < n {
            return Err(FormatError::Length);
        }
        let (head, rest) = self.bytes.split_at(n);
        self.bytes = rest;
        Ok(head)
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], FormatError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }
    fn u32(&mut self) -> Result<u32, FormatError> {
        Ok(u32::from_be_bytes(self.array()?))
    }
    fn u64(&mut self) -> Result<u64, FormatError> {
        Ok(u64::from_be_bytes(self.array()?))
    }
}

impl Signed {
    /// Read a challenge's text form. The MAC is not checked here: only the
    /// gateway holds the key.
    pub fn decode(text: &str) -> Result<Self, FormatError> {
        let text = text.trim();
        if text.len() > TEXT_MAX {
            return Err(FormatError::Encoding);
        }
        let bytes = B64
            .decode(text.as_bytes())
            .map_err(|_| FormatError::Encoding)?;
        let mut r = Reader { bytes: &bytes };
        let version = r.array::<1>()?[0];
        if version != VERSION {
            return Err(FormatError::Version(version));
        }
        let len = usize::from(r.array::<1>()?[0]);
        let network = std::str::from_utf8(r.take(len)?)
            .ok()
            .filter(|n| valid_network(n))
            .ok_or(FormatError::Network)?
            .to_owned();
        let height = r.u64()?;
        let block_hash = r.array()?;
        let nonce = r.array()?;
        let work = Work {
            memory_kib: r.u32()?,
            iterations: r.u32()?,
            difficulty: r.u64()?,
        };
        let mac = r.array()?;
        if !r.bytes.is_empty() {
            return Err(FormatError::Length);
        }
        work.check()?;
        Ok(Signed {
            challenge: Challenge {
                network,
                height,
                block_hash,
                nonce,
                work,
            },
            mac,
            bytes,
        })
    }

    /// The bytes the MAC covers.
    pub fn body(&self) -> &[u8] {
        &self.bytes[..self.bytes.len() - MAC_LEN]
    }

    /// The whole decoded challenge, MAC included: the work's salt.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// Hashes counters for one challenge, reusing its Argon2 memory from one
/// hash to the next.
pub struct Solver {
    argon2: Argon2<'static>,
    salt: Vec<u8>,
    work: Work,
    memory: Vec<Block>,
}

impl fmt::Debug for Solver {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Solver").field("work", &self.work).finish()
    }
}

impl Solver {
    pub fn new(signed: &Signed) -> Result<Self, FormatError> {
        let work = signed.challenge.work;
        let argon2 = work.argon2()?;
        let blocks = argon2.params().block_count();
        Ok(Self {
            argon2,
            salt: signed.bytes().to_vec(),
            work,
            memory: vec![Block::default(); blocks],
        })
    }

    pub fn work(&self) -> Work {
        self.work
    }

    /// The hash for `counter`.
    pub fn hash(&mut self, counter: u64) -> [u8; HASH_LEN] {
        let mut out = [0u8; HASH_LEN];
        // Every input was checked when the solver was made: the password is
        // 8 bytes, the salt far above Argon2's minimum, the output its size.
        self.argon2
            .hash_password_into_with_memory(
                &counter.to_be_bytes(),
                &self.salt,
                &mut out,
                &mut self.memory[..],
            )
            .expect("Argon2 inputs checked when the solver was made");
        out
    }

    /// Whether `counter` solves the challenge.
    pub fn solves(&mut self, counter: u64) -> bool {
        let hash = self.hash(counter);
        self.work.meets(&hash)
    }

    /// Try `count` counters, `start`, `start + stride`, ...: the first that
    /// solves, if any.
    pub fn search(&mut self, start: u64, count: u64, stride: u64) -> Option<u64> {
        let stride = stride.max(1);
        (0..count)
            .map(|i| start.saturating_add(i.saturating_mul(stride)))
            .find(|&c| self.solves(c))
    }
}

/// Whether `counter` solves `signed`. Allocates the challenge's memory for
/// one hash.
pub fn verify(signed: &Signed, counter: u64) -> Result<bool, FormatError> {
    Ok(Solver::new(signed)?.solves(counter))
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn tiny(difficulty: u64) -> Challenge {
        Challenge {
            network: "regtest".into(),
            height: 150,
            block_hash: [0xab; 32],
            nonce: [7; NONCE_LEN],
            work: Work {
                memory_kib: 64,
                iterations: 1,
                difficulty,
            },
        }
    }

    #[test]
    fn a_challenge_reads_back_as_written() {
        let c = tiny(16);
        let text = c.encode(&[9; MAC_LEN]);
        let s = Signed::decode(&text).unwrap();
        assert_eq!(s.challenge, c);
        assert_eq!(s.mac, [9; MAC_LEN]);
        assert_eq!(s.body(), c.body());
        assert_eq!(s.bytes().len(), c.body().len() + MAC_LEN);
        // URL-safe: it goes in JSON and in a shell argument as it is.
        assert!(
            text.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        );
    }

    #[test]
    fn malformed_challenges_are_refused() {
        let c = tiny(16);
        let good = c.encode(&[9; MAC_LEN]);
        let mut bytes = B64.decode(&good).unwrap();
        // Trailing and missing bytes.
        bytes.push(0);
        assert_eq!(
            Signed::decode(&B64.encode(&bytes)),
            Err(FormatError::Length)
        );
        bytes.truncate(bytes.len() - 2);
        assert_eq!(
            Signed::decode(&B64.encode(&bytes)),
            Err(FormatError::Length)
        );
        assert_eq!(Signed::decode("!!"), Err(FormatError::Encoding));
        assert_eq!(
            Signed::decode(&"A".repeat(TEXT_MAX + 1)),
            Err(FormatError::Encoding)
        );
        let mut v2 = B64.decode(&good).unwrap();
        v2[0] = 2;
        assert_eq!(
            Signed::decode(&B64.encode(&v2)),
            Err(FormatError::Version(2))
        );
        let mut net = c.clone();
        net.network = "Main".into();
        assert_eq!(
            Signed::decode(&net.encode(&[0; MAC_LEN])),
            Err(FormatError::Network)
        );
        for work in [
            Work {
                memory_kib: 4,
                ..c.work
            },
            Work {
                memory_kib: MEMORY_KIB_MAX + 1,
                ..c.work
            },
            Work {
                iterations: 0,
                ..c.work
            },
            Work {
                difficulty: 0,
                ..c.work
            },
            Work {
                difficulty: DIFFICULTY_MAX + 1,
                ..c.work
            },
        ] {
            let bad = Challenge { work, ..c.clone() };
            assert!(matches!(
                Signed::decode(&bad.encode(&[0; MAC_LEN])),
                Err(FormatError::Work(_))
            ));
        }
    }

    #[test]
    fn the_target_admits_one_hash_in_difficulty() {
        let w = |difficulty| Work {
            memory_kib: 64,
            iterations: 1,
            difficulty,
        };
        assert!(w(1).meets(&[0xff; 32]));
        let mut h = [0u8; 32];
        h[..8].copy_from_slice(&(u64::MAX / 4).to_be_bytes());
        assert!(w(4).meets(&h));
        h[..8].copy_from_slice(&(u64::MAX / 4 + 1).to_be_bytes());
        assert!(!w(4).meets(&h));
    }

    /// The hash is Argon2id as RFC 9106 defines it, so any implementation
    /// can check a solution: this one against the reference's output for
    /// the same inputs, computed with argon2's own one-shot API.
    #[test]
    fn the_hash_is_plain_argon2id_over_the_counter_and_the_challenge() {
        let text = tiny(16).encode(&[3; MAC_LEN]);
        let s = Signed::decode(&text).unwrap();
        let mut solver = Solver::new(&s).unwrap();
        let mut want = [0u8; 32];
        Argon2::new(
            Algorithm::Argon2id,
            Version::V0x13,
            Params::new(64, 1, 1, Some(32)).unwrap(),
        )
        .hash_password_into(&5u64.to_be_bytes(), s.bytes(), &mut want)
        .unwrap();
        assert_eq!(solver.hash(5), want);
        // Reusing the memory changes nothing.
        assert_eq!(solver.hash(5), want);
        assert_ne!(solver.hash(6), want);
    }

    #[test]
    fn a_found_counter_verifies_and_its_neighbours_mostly_do_not() {
        let text = tiny(64).encode(&[1; MAC_LEN]);
        let s = Signed::decode(&text).unwrap();
        let mut solver = Solver::new(&s).unwrap();
        let found = solver
            .search(0, 10_000, 1)
            .expect("a solution in 10,000 tries");
        assert!(verify(&s, found).unwrap());
        // The search found the first: nothing below it solves.
        assert!((0..found).all(|c| !solver.solves(c)));
        // A stride search finds a solution in its own residue class.
        let odd = solver.search(1, 10_000, 2).unwrap();
        assert_eq!(odd % 2, 1);
        assert!(verify(&s, odd).unwrap());
    }

    /// The vectors the browser solver's tests compare against
    /// (`web/src/lib/mcp-vectors.json`). They must match this code.
    #[test]
    fn the_shared_vectors_match() {
        let text = include_str!("../../web/src/lib/mcp-vectors.json");
        let v: serde_json::Value = serde_json::from_str(text).unwrap();
        for case in v["cases"].as_array().unwrap() {
            let challenge = case["challenge"].as_str().unwrap();
            let s = Signed::decode(challenge).unwrap();
            let mut solver = Solver::new(&s).unwrap();
            let counter = case["counter"].as_u64().unwrap();
            let hash = solver.hash(counter);
            let hex: String = hash.iter().map(|b| format!("{b:02x}")).collect();
            assert_eq!(hex, case["hash"].as_str().unwrap(), "{challenge}");
            assert_eq!(
                case["first_solution"].as_u64(),
                solver.search(0, 100_000, 1),
                "{challenge}"
            );
            assert_eq!(case["network"], s.challenge.network.as_str());
            assert_eq!(case["height"], s.challenge.height);
            assert_eq!(case["difficulty"], s.challenge.work.difficulty);
            assert_eq!(case["memory_kib"], s.challenge.work.memory_kib);
        }
    }
}
