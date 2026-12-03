//! The command-line solver, as a script runs it.

use std::io::Write as _;
use std::process::{Command, Stdio};

use satd_site_pow::{Challenge, MAC_LEN, Signed, Work, verify};

fn challenge() -> String {
    Challenge {
        network: "signet".into(),
        height: 300_000,
        block_hash: [0x11; 32],
        nonce: [0x22; 16],
        work: Work {
            memory_kib: 64,
            iterations: 1,
            difficulty: 16,
        },
    }
    .encode(&[0x33; MAC_LEN])
}

fn run(args: &[&str], stdin: &str) -> (bool, String, String) {
    let mut child = Command::new(env!("CARGO_BIN_EXE_satd-mcp-solve"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    (
        out.status.success(),
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

fn check(stdout: &str, text: &str) {
    let v: serde_json::Value = serde_json::from_str(stdout.trim()).unwrap();
    assert_eq!(v["challenge"], text);
    let counter = v["counter"].as_u64().unwrap();
    assert!(verify(&Signed::decode(text).unwrap(), counter).unwrap());
}

#[test]
fn it_solves_a_challenge_given_as_an_argument() {
    let text = challenge();
    let (ok, stdout, stderr) = run(&[&text], "");
    assert!(ok, "{stderr}");
    check(&stdout, &text);
    assert!(
        stderr.contains("signet challenge at height 300000"),
        "{stderr}"
    );
    assert!(stderr.contains("solved: counter"), "{stderr}");
}

#[test]
fn it_reads_the_challenge_endpoints_json_on_stdin_with_threads() {
    let text = challenge();
    let json = serde_json::json!({"network": "signet", "challenge": text, "height": 300000});
    let (ok, stdout, stderr) = run(&["-j", "3", "--quiet"], &json.to_string());
    assert!(ok, "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
    check(&stdout, &text);
}

#[test]
fn a_refusal_or_garbage_is_an_error() {
    let (ok, _, stderr) = run(&[], "{\"error\": \"rate limited\"}");
    assert!(!ok);
    assert!(stderr.contains("rate limited"), "{stderr}");
    let (ok, _, stderr) = run(&["not-a-challenge"], "");
    assert!(!ok);
    assert!(stderr.contains("not a challenge"), "{stderr}");
}
