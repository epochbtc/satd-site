//! Challenges and tokens: made and checked under the gateway's HMAC key,
//! with nothing stored per challenge or per token.
//!
//! A challenge's format is `satd_site_pow`'s. A token is the text
//! `satdmcp1_` followed by unpadded base64url of these bytes, integers
//! big-endian:
//!
//! | Bytes | Field |
//! |---|---|
//! | 1 | format version, 1 |
//! | 1 | length of the network's name |
//! | n | the network's name |
//! | 16 | a random ID |
//! | 8 | the height of the challenge it was minted from |
//! | 8 | the expiry height: valid while the network's tip is at or below it |
//! | 8 | the difficulty of the work it was minted with (a tier, later) |
//! | 32 | HMAC-SHA256 under the gateway's key |
//!
//! Challenge, stamp challenge and token MACs are made under the same key
//! with a different prefix each, so none can be passed off as another: a
//! stamp's cheap challenge (a NAP submission's over the onion) never mints
//! a token. Rotating the key ends every challenge and every token at once.

use std::fmt;
use std::path::Path;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use hmac::{Hmac, KeyInit, Mac};
use satd_site_pow::{Challenge, MAC_LEN, NONCE_LEN, Signed, Work, valid_network};
use sha2::Sha256;

/// How far below the tip a challenge's block may be, in blocks (about a
/// day).
pub const CHALLENGE_BLOCKS: u64 = 144;

/// How long a token lasts, in blocks of its own network from its
/// challenge's height (about 30 days).
pub const TOKEN_BLOCKS: u64 = 4320;

/// What a token's text starts with.
pub const TOKEN_PREFIX: &str = "satdmcp1_";

const TOKEN_VERSION: u8 = 1;
const ID_LEN: usize = 16;
/// The longest token text accepted.
const TOKEN_TEXT_MAX: usize = 256;

const CHALLENGE_DOMAIN: &[u8] = b"satd-site mcp challenge\0";
const TOKEN_DOMAIN: &[u8] = b"satd-site mcp token\0";
const STAMP_DOMAIN: &[u8] = b"satd-site nap stamp challenge\0";

/// The shortest key accepted, in bytes.
pub const KEY_MIN: usize = 32;

/// The gateway's HMAC key. Never logged or shown.
#[derive(Clone)]
pub struct Key(Vec<u8>);

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Key(..)")
    }
}

impl Key {
    /// Read a key file: at least 32 bytes as hex (64 hex digits; `openssl
    /// rand -hex 32` writes one), surrounding whitespace ignored.
    pub fn load(path: &Path) -> Result<Self, String> {
        let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        Self::from_hex(text.trim()).map_err(|e| format!("{}: {e}", path.display()))
    }

    pub fn from_hex(hex: &str) -> Result<Self, String> {
        let bytes = decode_hex(hex).ok_or("not hex")?;
        if bytes.len() < KEY_MIN {
            return Err(format!(
                "{} bytes; the key needs at least {KEY_MIN} (64 hex digits)",
                bytes.len()
            ));
        }
        Ok(Self(bytes))
    }

    fn mac(&self, domain: &[u8], body: &[u8]) -> Hmac<Sha256> {
        let mut mac =
            <Hmac<Sha256> as KeyInit>::new_from_slice(&self.0).expect("HMAC takes any key length");
        mac.update(domain);
        mac.update(body);
        mac
    }

    fn sign(&self, domain: &[u8], body: &[u8]) -> [u8; MAC_LEN] {
        self.mac(domain, body).finalize().into_bytes().into()
    }

    /// Constant-time.
    fn verify(&self, domain: &[u8], body: &[u8], tag: &[u8]) -> bool {
        self.mac(domain, body).verify_slice(tag).is_ok()
    }
}

pub fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect()
}

pub fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn random<const N: usize>() -> [u8; N] {
    let mut out = [0u8; N];
    // The operating system's generator; a gateway without one cannot mint
    // safely at all.
    getrandom::fill(&mut out).expect("the operating system's random generator");
    out
}

/// A valid token's contents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TokenInfo {
    /// The token's random ID: the key for its bucket. Names no person.
    pub id: [u8; ID_LEN],
    pub network: String,
    /// The height of the challenge it was minted from.
    pub issued_height: u64,
    /// Valid while the network's tip is at or below this height.
    pub expiry_height: u64,
    /// The work it was minted with.
    pub difficulty: u64,
    /// `expiry_height` less the tip the token was checked against.
    pub blocks_left: u64,
}

/// Why a token is refused. Its `Display` is the message for the client.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TokenRefusal {
    /// Not a token's text at all.
    Malformed,
    /// Not made under this gateway's key: forged, or minted before the key
    /// was rotated.
    Unknown,
    /// Minted for another network.
    OtherNetwork { token: String, asked: String },
    /// The network's tip has passed its expiry height.
    Expired {
        network: String,
        expiry_height: u64,
        tip_height: u64,
    },
}

impl TokenRefusal {
    /// A stable code for the refusal, for clients to act on.
    pub fn reason(&self) -> &'static str {
        match self {
            TokenRefusal::Malformed => "malformed",
            TokenRefusal::Unknown => "unknown",
            TokenRefusal::OtherNetwork { .. } => "other_network",
            TokenRefusal::Expired { .. } => "expired",
        }
    }
}

impl fmt::Display for TokenRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TokenRefusal::Malformed => f.write_str("not an MCP token of this site"),
            TokenRefusal::Unknown => f.write_str(
                "not a token this site issued, or the site's key has changed since: mint a new one",
            ),
            TokenRefusal::OtherNetwork { token, asked } => write!(
                f,
                "this token is for {token}, not {asked}: mint one on {asked}'s page"
            ),
            TokenRefusal::Expired {
                network,
                expiry_height,
                tip_height,
            } => write!(
                f,
                "this token expired at block {expiry_height}; {network}'s tip is {tip_height}, \
                 {} blocks past it: mint a new one",
                tip_height.saturating_sub(*expiry_height)
            ),
        }
    }
}

/// Why a solution is refused at the mint, before its work is checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChallengeRefusal {
    /// Not a challenge's text.
    Malformed(String),
    /// Not made under this gateway's key.
    Unknown,
    /// Issued for another network.
    OtherNetwork { challenge: String, asked: String },
}

/// Makes and checks challenges and tokens.
#[derive(Debug, Clone)]
pub struct Mint {
    key: Key,
    work: Work,
}

impl Mint {
    pub fn new(key: Key, work: Work) -> Self {
        Self { key, work }
    }

    /// The work new challenges ask for.
    pub fn work(&self) -> Work {
        self.work
    }

    /// A new challenge for `network` at its tip, with a fresh random nonce.
    pub fn challenge(&self, network: &str, height: u64, block_hash: [u8; 32]) -> String {
        self.challenge_with_nonce(network, height, block_hash, random())
    }

    pub fn challenge_with_nonce(
        &self,
        network: &str,
        height: u64,
        block_hash: [u8; 32],
        nonce: [u8; NONCE_LEN],
    ) -> String {
        self.make(
            CHALLENGE_DOMAIN,
            network,
            height,
            block_hash,
            nonce,
            self.work,
        )
    }

    /// A new stamp challenge for `network` at its tip, asking `work`: the
    /// same format and work as a token's challenge, under a MAC of its own,
    /// so it is good for a stamp and never for a token.
    pub fn stamp_challenge(
        &self,
        network: &str,
        height: u64,
        block_hash: [u8; 32],
        work: Work,
    ) -> String {
        self.make(STAMP_DOMAIN, network, height, block_hash, random(), work)
    }

    fn make(
        &self,
        domain: &[u8],
        network: &str,
        height: u64,
        block_hash: [u8; 32],
        nonce: [u8; NONCE_LEN],
        work: Work,
    ) -> String {
        let c = Challenge {
            network: network.to_owned(),
            height,
            block_hash,
            nonce,
            work,
        };
        c.encode(&self.key.sign(domain, &c.body()))
    }

    /// Read a challenge sent back to `network`'s mint and check it was made
    /// here, for that network. Its height, its block and its work are the
    /// caller's to check.
    pub fn open_challenge(&self, network: &str, text: &str) -> Result<Signed, ChallengeRefusal> {
        self.open(CHALLENGE_DOMAIN, network, text)
    }

    /// Read a stamp's challenge, as [`Mint::open_challenge`] does a token's.
    pub fn open_stamp(&self, network: &str, text: &str) -> Result<Signed, ChallengeRefusal> {
        self.open(STAMP_DOMAIN, network, text)
    }

    fn open(&self, domain: &[u8], network: &str, text: &str) -> Result<Signed, ChallengeRefusal> {
        let signed =
            Signed::decode(text).map_err(|e| ChallengeRefusal::Malformed(e.to_string()))?;
        if !self.key.verify(domain, signed.body(), &signed.mac) {
            return Err(ChallengeRefusal::Unknown);
        }
        if signed.challenge.network != network {
            return Err(ChallengeRefusal::OtherNetwork {
                challenge: signed.challenge.network.clone(),
                asked: network.to_owned(),
            });
        }
        Ok(signed)
    }

    /// A new token for `network`, from a challenge at `issued_height` solved
    /// with `difficulty`'s work.
    pub fn issue_token(&self, network: &str, issued_height: u64, difficulty: u64) -> String {
        self.issue_token_with_id(network, issued_height, difficulty, random())
    }

    fn issue_token_with_id(
        &self,
        network: &str,
        issued_height: u64,
        difficulty: u64,
        id: [u8; ID_LEN],
    ) -> String {
        let mut body = Vec::with_capacity(64 + network.len());
        body.push(TOKEN_VERSION);
        body.push(u8::try_from(network.len()).unwrap_or(u8::MAX));
        body.extend_from_slice(network.as_bytes());
        body.extend_from_slice(&id);
        body.extend_from_slice(&issued_height.to_be_bytes());
        body.extend_from_slice(&issued_height.saturating_add(TOKEN_BLOCKS).to_be_bytes());
        body.extend_from_slice(&difficulty.to_be_bytes());
        let mac = self.key.sign(TOKEN_DOMAIN, &body);
        body.extend_from_slice(&mac);
        format!("{TOKEN_PREFIX}{}", B64.encode(body))
    }

    /// Check a token presented on `network` whose tip is `tip_height`. The
    /// MAC is checked before anything the token says is believed.
    pub fn verify_token(
        &self,
        network: &str,
        token: &str,
        tip_height: u64,
    ) -> Result<TokenInfo, TokenRefusal> {
        let token = token.trim();
        if token.len() > TOKEN_TEXT_MAX {
            return Err(TokenRefusal::Malformed);
        }
        let bytes = token
            .strip_prefix(TOKEN_PREFIX)
            .and_then(|b| B64.decode(b).ok())
            .ok_or(TokenRefusal::Malformed)?;
        if bytes.len() < MAC_LEN + 2 {
            return Err(TokenRefusal::Malformed);
        }
        let (body, mac) = bytes.split_at(bytes.len() - MAC_LEN);
        if !self.key.verify(TOKEN_DOMAIN, body, mac) {
            return Err(TokenRefusal::Unknown);
        }
        // Made here, so well formed; read it carefully all the same.
        let info = parse_token_body(body).ok_or(TokenRefusal::Malformed)?;
        if info.network != network {
            return Err(TokenRefusal::OtherNetwork {
                token: info.network,
                asked: network.to_owned(),
            });
        }
        if tip_height > info.expiry_height {
            return Err(TokenRefusal::Expired {
                network: info.network,
                expiry_height: info.expiry_height,
                tip_height,
            });
        }
        Ok(TokenInfo {
            blocks_left: info.expiry_height - tip_height,
            ..info
        })
    }
}

fn parse_token_body(body: &[u8]) -> Option<TokenInfo> {
    let (&version, rest) = body.split_first()?;
    if version != TOKEN_VERSION {
        return None;
    }
    let (&len, rest) = rest.split_first()?;
    let (name, rest) = rest.split_at_checked(usize::from(len))?;
    let network = std::str::from_utf8(name)
        .ok()
        .filter(|n| valid_network(n))?;
    let (id, rest) = rest.split_at_checked(ID_LEN)?;
    let u64_at = |at: usize| -> Option<u64> {
        Some(u64::from_be_bytes(rest.get(at..at + 8)?.try_into().ok()?))
    };
    if rest.len() != 24 {
        return None;
    }
    Some(TokenInfo {
        id: id.try_into().ok()?,
        network: network.to_owned(),
        issued_height: u64_at(0)?,
        expiry_height: u64_at(8)?,
        difficulty: u64_at(16)?,
        blocks_left: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mint(key_byte: u8) -> Mint {
        Mint::new(
            Key(vec![key_byte; 32]),
            Work {
                memory_kib: 64,
                iterations: 1,
                difficulty: 8,
            },
        )
    }

    #[test]
    fn a_key_file_is_hex_of_at_least_32_bytes() {
        assert!(Key::from_hex(&"ab".repeat(32)).is_ok());
        assert!(Key::from_hex(&"ab".repeat(64)).is_ok());
        let short = Key::from_hex(&"ab".repeat(31)).unwrap_err();
        assert!(short.contains("at least 32"), "{short}");
        assert!(Key::from_hex("xyz").is_err());
        assert!(Key::from_hex("abc").is_err());
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mcp.key");
        std::fs::write(&path, format!("{}\n", "0f".repeat(32))).unwrap();
        assert!(Key::load(&path).is_ok());
        // The key never shows in a debug print.
        assert_eq!(format!("{:?}", Key::load(&path).unwrap()), "Key(..)");
    }

    #[test]
    fn a_challenge_opens_only_under_its_key_and_for_its_network() {
        let m = mint(1);
        let text = m.challenge("main", 900_000, [0xcd; 32]);
        let signed = m.open_challenge("main", &text).unwrap();
        assert_eq!(signed.challenge.height, 900_000);
        assert_eq!(signed.challenge.work, m.work());
        assert_eq!(
            mint(2).open_challenge("main", &text),
            Err(ChallengeRefusal::Unknown)
        );
        assert_eq!(
            m.open_challenge("signet", &text),
            Err(ChallengeRefusal::OtherNetwork {
                challenge: "main".into(),
                asked: "signet".into()
            })
        );
        assert!(matches!(
            m.open_challenge("main", "nope"),
            Err(ChallengeRefusal::Malformed(_))
        ));
        // Two challenges at the same tip differ by their nonce.
        assert_ne!(text, m.challenge("main", 900_000, [0xcd; 32]));
    }

    #[test]
    fn a_stamp_challenge_is_never_a_tokens_and_a_tokens_never_a_stamps() {
        let m = mint(1);
        let cheap = Work {
            difficulty: 2,
            ..m.work()
        };
        let stamp = m.stamp_challenge("main", 10, [1; 32], cheap);
        let signed = m.open_stamp("main", &stamp).unwrap();
        assert_eq!(signed.challenge.work, cheap);
        assert_eq!(signed.challenge.height, 10);
        // A stamp's cheap challenge mints no token, and a token's challenge
        // is no stamp.
        assert_eq!(
            m.open_challenge("main", &stamp),
            Err(ChallengeRefusal::Unknown)
        );
        let token_challenge = m.challenge("main", 10, [1; 32]);
        assert_eq!(
            m.open_stamp("main", &token_challenge),
            Err(ChallengeRefusal::Unknown)
        );
        assert_eq!(
            mint(2).open_stamp("main", &stamp),
            Err(ChallengeRefusal::Unknown)
        );
        assert!(matches!(
            m.open_stamp("signet", &stamp),
            Err(ChallengeRefusal::OtherNetwork { .. })
        ));
    }

    #[test]
    fn a_challenge_is_not_a_token_and_a_token_not_a_challenge() {
        let m = mint(1);
        let challenge = m.challenge("main", 10, [0; 32]);
        let token = m.issue_token("main", 10, 8);
        assert_eq!(
            m.verify_token("main", &format!("{TOKEN_PREFIX}{challenge}"), 10),
            Err(TokenRefusal::Unknown)
        );
        let bare = token.strip_prefix(TOKEN_PREFIX).unwrap();
        assert!(m.open_challenge("main", bare).is_err());
    }

    #[test]
    fn a_token_lasts_4320_blocks_from_its_challenge() {
        let m = mint(1);
        let token = m.issue_token("signet", 1000, 8);
        assert!(token.starts_with(TOKEN_PREFIX));
        let info = m.verify_token("signet", &token, 1000).unwrap();
        assert_eq!(info.network, "signet");
        assert_eq!(info.issued_height, 1000);
        assert_eq!(info.expiry_height, 5320);
        assert_eq!(info.blocks_left, 4320);
        assert_eq!(info.difficulty, 8);
        assert_eq!(
            m.verify_token("signet", &token, 5320).unwrap().blocks_left,
            0
        );
        let expired = m.verify_token("signet", &token, 5321).unwrap_err();
        assert_eq!(
            expired,
            TokenRefusal::Expired {
                network: "signet".into(),
                expiry_height: 5320,
                tip_height: 5321
            }
        );
        let message = expired.to_string();
        assert!(message.contains("expired at block 5320"), "{message}");
        assert!(message.contains("tip is 5321"), "{message}");
        assert_eq!(expired.reason(), "expired");
    }

    #[test]
    fn a_token_is_refused_on_another_network_under_another_key_or_altered() {
        let m = mint(1);
        let token = m.issue_token("main", 1000, 8);
        let other = m.verify_token("signet", &token, 1000).unwrap_err();
        assert_eq!(other.reason(), "other_network");
        assert!(
            other.to_string().contains("for main, not signet"),
            "{other}"
        );
        // Rotating the key ends it.
        assert_eq!(
            mint(2).verify_token("main", &token, 1000),
            Err(TokenRefusal::Unknown)
        );
        // Any changed byte breaks the MAC: here, a later expiry.
        let mut bytes = B64
            .decode(token.strip_prefix(TOKEN_PREFIX).unwrap())
            .unwrap();
        let at = 2 + 4 + ID_LEN + 8;
        bytes[at + 7] ^= 0xff;
        let altered = format!("{TOKEN_PREFIX}{}", B64.encode(&bytes));
        assert_eq!(
            m.verify_token("main", &altered, 1000),
            Err(TokenRefusal::Unknown)
        );
        for bad in ["", "satdmcp1_", "satdmcp1_!!", "Bearer x", &"a".repeat(300)] {
            assert_eq!(
                m.verify_token("main", bad, 1000),
                Err(TokenRefusal::Malformed),
                "{bad}"
            );
        }
    }

    #[test]
    fn tokens_are_distinct_and_name_nothing_but_their_network() {
        let m = mint(1);
        let a = m
            .verify_token("main", &m.issue_token("main", 5, 8), 5)
            .unwrap();
        let b = m
            .verify_token("main", &m.issue_token("main", 5, 8), 5)
            .unwrap();
        assert_ne!(a.id, b.id);
        let fixed = m.issue_token_with_id("main", 5, 8, [0; ID_LEN]);
        assert_eq!(
            m.issue_token_with_id("main", 5, 8, [0; ID_LEN]),
            fixed,
            "deterministic for a given ID"
        );
    }
}
