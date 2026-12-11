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
//!
//! It solves a NAP submission's stamp challenge the same way: the line it
//! prints is the stamp the attest page's form takes.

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
    /// at the default parameters). At most this machine's cores, 64, and
    /// what `--memory-max` holds.
    #[arg(long, short = 'j', default_value_t = 1)]
    threads: u32,
    /// The memory all threads together may hold, in MiB. One thread runs
    /// whatever the challenge asks.
    #[arg(long, default_value_t = MEMORY_BUDGET_MIB)]
    memory_max: u32,
    /// The first counter to try (for tests).
    #[arg(long, default_value_t = 0, hide = true)]
    start_counter: u64,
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
        None => solve(
            args.challenge.as_deref(),
            args.threads,
            args.memory_max,
            args.start_counter,
            args.quiet,
        ),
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

/// The most threads, whatever the machine.
const THREADS_MAX: u32 = 64;

/// The memory all threads together may hold by default, in MiB.
const MEMORY_BUDGET_MIB: u32 = 4096;

/// `asked`, but at least 1 and at most the machine's cores, [`THREADS_MAX`],
/// and as many threads as `budget_mib` holds at `memory_kib` each.
fn thread_count(asked: u32, memory_kib: u32, budget_mib: u32) -> u32 {
    let cores = std::thread::available_parallelism()
        .map(|n| u32::try_from(n.get()).unwrap_or(u32::MAX))
        .unwrap_or(1);
    let by_memory = u32::try_from(u64::from(budget_mib) * 1024 / u64::from(memory_kib.max(1)))
        .unwrap_or(u32::MAX);
    asked.clamp(1, cores.min(THREADS_MAX).min(by_memory).max(1))
}

/// Search the counters from `first` on with `threads` threads, thread `t`
/// trying `first + t`, `first + t + threads`, and so on. `make(t)` builds
/// thread `t`'s test of a counter. `progress` is called about every 100 ms
/// with the hashes so far.
///
/// Returns the lowest solving counter any thread found, or `None` when every
/// counter was tried. A solve stands even if another thread panicked. Every
/// thread is stopped before this returns, whatever went wrong.
fn search<F>(
    threads: u32,
    first: u64,
    mut make: impl FnMut(u32) -> Result<F, String>,
    mut progress: impl FnMut(u64),
) -> Result<Option<u64>, String>
where
    F: FnMut(u64) -> bool + Send,
{
    let done = AtomicBool::new(false);
    let solved = AtomicBool::new(false);
    let hashes = AtomicU64::new(0);
    let found = AtomicU64::new(u64::MAX);
    let outcome = std::thread::scope(|scope| {
        let mut workers = Vec::new();
        let mut failed = None;
        for t in 0..threads {
            let mut solves = match make(t) {
                Ok(f) => f,
                Err(e) => {
                    failed = Some(e);
                    break;
                }
            };
            let (done, solved, hashes, found) = (&done, &solved, &hashes, &found);
            let spawned = std::thread::Builder::new().spawn_scoped(scope, move || {
                // Each thread's counters, until the counter space runs out.
                let mut next = first.checked_add(u64::from(t));
                while let Some(counter) = next {
                    if done.load(Ordering::Relaxed) {
                        break;
                    }
                    if solves(counter) {
                        found.fetch_min(counter, Ordering::SeqCst);
                        solved.store(true, Ordering::SeqCst);
                        done.store(true, Ordering::SeqCst);
                    }
                    hashes.fetch_add(1, Ordering::Relaxed);
                    next = counter.checked_add(u64::from(threads));
                }
            });
            match spawned {
                Ok(w) => workers.push(w),
                Err(e) => {
                    failed = Some(format!("starting a solver thread: {e}"));
                    break;
                }
            }
        }
        if failed.is_none() {
            // Until a solve, or every thread has ended (run out or panicked).
            while !done.load(Ordering::SeqCst) && !workers.iter().all(|w| w.is_finished()) {
                std::thread::sleep(Duration::from_millis(100));
                progress(hashes.load(Ordering::Relaxed));
            }
        }
        // Stop whatever still runs, then collect the threads.
        done.store(true, Ordering::SeqCst);
        let panicked = workers
            .into_iter()
            .fold(false, |p, w| w.join().is_err() || p);
        (failed, panicked)
    });
    if solved.load(Ordering::SeqCst) {
        return Ok(Some(found.load(Ordering::SeqCst)));
    }
    match outcome {
        (Some(e), _) => Err(e),
        (None, true) => Err("a solver thread panicked".into()),
        (None, false) => Ok(None),
    }
}

fn solve(
    arg: Option<&str>,
    asked: u32,
    budget_mib: u32,
    first: u64,
    quiet: bool,
) -> Result<(), String> {
    let text = read_challenge(arg)?;
    // Decoding refuses work out of bounds, a difficulty above 2^40 among it.
    let signed = Signed::decode(&text).map_err(|e| e.to_string())?;
    let c = &signed.challenge;
    let work = c.work;
    let threads = thread_count(asked, work.memory_kib, budget_mib);
    if threads != asked.max(1) && !quiet {
        eprintln!(
            "{asked} threads asked; capped at {threads} (this machine's cores, at most \
             {THREADS_MAX}, and {budget_mib} MiB at {} MiB a thread)",
            work.memory_kib / 1024,
        );
    }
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
    let start = Instant::now();
    let mut last = Instant::now();
    let mut total = 0;
    let found = search(
        threads,
        first,
        |_| {
            let mut solver = Solver::new(&signed).map_err(|e| e.to_string())?;
            Ok(move |counter| solver.solves(counter))
        },
        |n| {
            total = n;
            if !quiet && last.elapsed() >= Duration::from_secs(10) {
                last = Instant::now();
                let secs = start.elapsed().as_secs_f64();
                let rate = n as f64 / secs;
                eprintln!(
                    "{n} hashes in {}, {rate:.1}/s; a solve takes {} on average at this rate",
                    minutes(secs),
                    minutes(work.difficulty as f64 / rate),
                );
            }
        },
    )?;
    let Some(counter) = found else {
        return Err("no counter solves the challenge: every counter was tried".into());
    };
    if !quiet {
        eprintln!(
            "solved: counter {counter} after about {total} hashes in {}",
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
        difficulty: satd_site_pow::DIFFICULTY_MAX,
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    /// `f` on its own thread, failing the test if it takes more than 30 s
    /// (a hung monitor) instead of hanging the run.
    fn within_30s<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        rx.recv_timeout(Duration::from_secs(30))
            .expect("the search did not return")
    }

    #[test]
    fn a_panicking_thread_ends_the_search_with_an_error() {
        let out = within_30s(|| {
            search(
                1,
                0,
                |_| Ok(|_: u64| -> bool { panic!("solver broke") }),
                |_| {},
            )
        });
        assert_eq!(out, Err("a solver thread panicked".into()));
    }

    #[test]
    fn a_solve_stands_when_another_thread_panicked() {
        let out = within_30s(|| {
            search(
                2,
                0,
                |t| {
                    Ok(move |counter: u64| -> bool {
                        if t == 0 {
                            panic!("solver broke");
                        }
                        // Thread 1 tries 1, 3, 5, ...; solve once thread 0
                        // has surely panicked.
                        std::thread::sleep(Duration::from_millis(1));
                        counter == 301
                    })
                },
                |_| {},
            )
        });
        assert_eq!(out, Ok(Some(301)));
    }

    #[test]
    fn a_thread_that_cannot_be_made_stops_the_ones_already_running() {
        let out = within_30s(|| {
            search(
                3,
                0,
                |t| {
                    if t == 2 {
                        Err("no memory".into())
                    } else {
                        // Never solves: the search ends only if stopped.
                        Ok(|_: u64| -> bool { false })
                    }
                },
                |_| {},
            )
        });
        assert_eq!(out, Err("no memory".into()));
    }

    #[test]
    fn the_counter_space_running_out_is_not_a_solve() {
        let out = within_30s(|| search(2, u64::MAX - 3, |_| Ok(|_: u64| false), |_| {}));
        assert_eq!(out, Ok(None));
        let out = within_30s(|| search(1, u64::MAX, |_| Ok(|c: u64| c == u64::MAX), |_| {}));
        assert_eq!(out, Ok(Some(u64::MAX)));
    }

    #[test]
    fn threads_are_capped_by_the_memory_budget() {
        // 1 GiB a thread in a 4 GiB budget: at most 4, whatever was asked.
        assert!(thread_count(64, 1 << 20, 4096) <= 4);
        // One thread even when one does not fit the budget.
        assert_eq!(thread_count(8, 1 << 20, 100), 1);
        assert_eq!(thread_count(0, 65536, 4096), 1);
    }
}
