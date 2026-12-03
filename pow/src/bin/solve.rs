//! `satd-mcp-solve`: solve a satd-site MCP token challenge from the command
//! line, for an agent or a script with no browser.
//!
//! ```sh
//! curl -s https://SITE/api/v1/main/mcp/challenge | satd-mcp-solve \
//!   | curl -s -H 'content-type: application/json' --data-binary @- \
//!       https://SITE/api/v1/main/mcp/token
//! ```
//!
//! It reads the challenge (its text, or the challenge endpoint's JSON),
//! finds a counter that solves it, and prints the token endpoint's request
//! body: `{"challenge": "...", "counter": N}`. Progress goes to standard
//! error. It makes no network request of its own.

use std::io::{IsTerminal as _, Read as _};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use clap::{Parser, Subcommand};
use satd_site_pow::{Challenge, MAC_LEN, NONCE_LEN, Signed, Solver, Work};

#[derive(Parser)]
#[command(version, about = "Solve a satd-site MCP token challenge")]
#[command(args_conflicts_with_subcommands = true)]
struct Args {
    #[command(subcommand)]
    command: Option<Command>,
    /// The challenge: its text, or the JSON the challenge endpoint answers
    /// with. Read from standard input when left out or `-`.
    challenge: Option<String>,
    /// Threads to search with. Each holds the challenge's memory (64 MiB
    /// at the default parameters).
    #[arg(long, short = 'j', default_value_t = 1)]
    threads: u32,
    /// No progress on standard error.
    #[arg(long, short)]
    quiet: bool,
}

#[derive(Subcommand)]
enum Command {
    /// Measure this machine's hash rate at the given parameters and print
    /// the difficulty that takes the given time on one core.
    Calibrate {
        #[arg(long, default_value_t = 65536)]
        memory_kib: u32,
        #[arg(long, default_value_t = 1)]
        iterations: u32,
        /// How long to measure for.
        #[arg(long, default_value_t = 60)]
        seconds: u64,
        /// The solve time to suggest a difficulty for, in minutes.
        #[arg(long, default_value_t = 10.0)]
        minutes: f64,
    },
}

fn main() -> ExitCode {
    let args = Args::parse();
    let result = match args.command {
        Some(Command::Calibrate {
            memory_kib,
            iterations,
            seconds,
            minutes,
        }) => calibrate(memory_kib, iterations, seconds, minutes),
        None => solve(args.challenge.as_deref(), args.threads.max(1), args.quiet),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("satd-mcp-solve: {e}");
            ExitCode::FAILURE
        }
    }
}

/// The challenge's text, from the argument or standard input, either bare
/// or inside the challenge endpoint's JSON.
fn read_challenge(arg: Option<&str>) -> Result<String, String> {
    let input = match arg {
        Some(text) if text != "-" => text.to_owned(),
        _ => {
            if std::io::stdin().is_terminal() {
                return Err("give the challenge as an argument or on standard input".into());
            }
            let mut text = String::new();
            std::io::stdin()
                .take(64 * 1024)
                .read_to_string(&mut text)
                .map_err(|e| format!("standard input: {e}"))?;
            text
        }
    };
    let input = input.trim();
    if input.starts_with('{') {
        let v: serde_json::Value =
            serde_json::from_str(input).map_err(|e| format!("not JSON: {e}"))?;
        if let Some(error) = v.get("error").and_then(|e| e.as_str()) {
            return Err(format!("the site refused a challenge: {error}"));
        }
        return v
            .get("challenge")
            .and_then(|c| c.as_str())
            .map(str::to_owned)
            .ok_or_else(|| "the JSON has no \"challenge\"".into());
    }
    Ok(input.to_owned())
}

fn minutes(secs: f64) -> String {
    if secs < 120.0 {
        format!("{secs:.0} s")
    } else {
        format!("{:.1} min", secs / 60.0)
    }
}

fn solve(arg: Option<&str>, threads: u32, quiet: bool) -> Result<(), String> {
    let text = read_challenge(arg)?;
    let signed = Signed::decode(&text).map_err(|e| e.to_string())?;
    let c = &signed.challenge;
    let work = c.work;
    if !quiet {
        eprintln!(
            "{} challenge at height {}: Argon2id {} MiB x{}, about {} hashes, {} thread{}",
            c.network,
            c.height,
            work.memory_kib / 1024,
            work.iterations,
            work.difficulty,
            threads,
            if threads == 1 { "" } else { "s" },
        );
    }
    let done = AtomicBool::new(false);
    let hashes = AtomicU64::new(0);
    let found = AtomicU64::new(u64::MAX);
    let start = Instant::now();
    std::thread::scope(|scope| -> Result<(), String> {
        let mut workers = Vec::new();
        for t in 0..threads {
            let mut solver = Solver::new(&signed).map_err(|e| e.to_string())?;
            let (done, hashes, found) = (&done, &hashes, &found);
            workers.push(scope.spawn(move || {
                let mut counter = u64::from(t);
                while !done.load(Ordering::Relaxed) {
                    if solver.solves(counter) {
                        found.fetch_min(counter, Ordering::SeqCst);
                        done.store(true, Ordering::SeqCst);
                    }
                    hashes.fetch_add(1, Ordering::Relaxed);
                    counter = counter.saturating_add(u64::from(threads));
                }
            }));
        }
        let mut last = Instant::now();
        while !done.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(100));
            if !quiet && last.elapsed() >= Duration::from_secs(10) {
                last = Instant::now();
                let n = hashes.load(Ordering::Relaxed);
                let secs = start.elapsed().as_secs_f64();
                let rate = n as f64 / secs;
                eprintln!(
                    "{n} hashes in {}, {rate:.1}/s; a solve takes {} on average at this rate",
                    minutes(secs),
                    minutes(work.difficulty as f64 / rate),
                );
            }
        }
        for w in workers {
            w.join()
                .map_err(|_| "a solver thread panicked".to_owned())?;
        }
        Ok(())
    })?;
    let counter = found.load(Ordering::SeqCst);
    if !quiet {
        eprintln!(
            "solved: counter {counter} after {} hashes in {}",
            hashes.load(Ordering::Relaxed),
            minutes(start.elapsed().as_secs_f64()),
        );
    }
    println!(
        "{}",
        serde_json::json!({"challenge": text, "counter": counter})
    );
    Ok(())
}

fn calibrate(
    memory_kib: u32,
    iterations: u32,
    seconds: u64,
    target_min: f64,
) -> Result<(), String> {
    let work = Work {
        memory_kib,
        iterations,
        difficulty: u64::MAX,
    };
    let challenge = Challenge {
        network: "regtest".into(),
        height: 0,
        block_hash: [0; 32],
        nonce: [0x5a; NONCE_LEN],
        work,
    };
    let signed = Signed::decode(&challenge.encode(&[0; MAC_LEN])).map_err(|e| e.to_string())?;
    let mut solver = Solver::new(&signed).map_err(|e| e.to_string())?;
    // One hash to touch the memory, not timed.
    solver.hash(u64::MAX);
    let start = Instant::now();
    let mut n: u64 = 0;
    while start.elapsed() < Duration::from_secs(seconds) {
        std::hint::black_box(solver.hash(n));
        n += 1;
    }
    let secs = start.elapsed().as_secs_f64();
    let rate = n as f64 / secs;
    let difficulty = (rate * target_min * 60.0).round() as u64;
    println!(
        "{}",
        serde_json::json!({
            "memory_kib": memory_kib,
            "iterations": iterations,
            "hashes": n,
            "seconds": secs,
            "hashes_per_sec": rate,
            "ms_per_hash": 1000.0 / rate,
            "target_minutes": target_min,
            "difficulty": difficulty,
        })
    );
    Ok(())
}
