//! The MCP token solver for the browser, built for `wasm32-unknown-unknown`
//! and run in a web worker (`web/static/mcp-solver/`).
//!
//! A plain C-style interface, so it needs no generated JavaScript glue:
//!
//! 1. `input()` gives the address of a buffer of `INPUT_MAX` bytes; the
//!    caller writes the challenge's text there.
//! 2. `load(len)` reads it and sets up the solver: 0 on success, a negative
//!    number if the text is not a challenge.
//! 3. `search(start, count, stride)` tries `count` counters, `start`,
//!    `start + stride`, ...: the index of the first that solves, or -1.
//! 4. `hash(counter)` hashes one counter into the buffer `output()` points
//!    at (for tests).
//!
//! The counters are 32-bit here: a browser never gets near 2^32 hashes of a
//! challenge.

use std::cell::RefCell;

use satd_site_pow::{HASH_LEN, Signed, Solver, TEXT_MAX};

/// The input buffer's size: any challenge's text fits.
pub const INPUT_MAX: usize = TEXT_MAX;

struct State {
    input: [u8; INPUT_MAX],
    output: [u8; HASH_LEN],
    solver: Option<Solver>,
}

thread_local! {
    static STATE: RefCell<State> = const {
        RefCell::new(State {
            input: [0; INPUT_MAX],
            output: [0; HASH_LEN],
            solver: None,
        })
    };
}

/// The address of the input buffer.
#[unsafe(no_mangle)]
pub extern "C" fn input() -> *mut u8 {
    STATE.with(|s| s.borrow_mut().input.as_mut_ptr())
}

/// The address of the last `hash`'s output.
#[unsafe(no_mangle)]
pub extern "C" fn output() -> *const u8 {
    STATE.with(|s| s.borrow().output.as_ptr())
}

/// Load the challenge whose text is the input buffer's first `len` bytes.
/// 0 on success; -1 if `len` is too long or the text not UTF-8; -2 if it is
/// not a challenge this solver can work.
#[unsafe(no_mangle)]
pub extern "C" fn load(len: u32) -> i32 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        s.solver = None;
        let Some(bytes) = usize::try_from(len).ok().and_then(|n| s.input.get(..n)) else {
            return -1;
        };
        let Ok(text) = std::str::from_utf8(bytes) else {
            return -1;
        };
        match Signed::decode(text).and_then(|signed| Solver::new(&signed)) {
            Ok(solver) => {
                s.solver = Some(solver);
                0
            }
            Err(_) => -2,
        }
    })
}

/// Try `count` counters from `start`, `stride` apart: the index (0 to
/// `count - 1`) of the first that solves, -1 if none does, -2 if no
/// challenge is loaded.
#[unsafe(no_mangle)]
pub extern "C" fn search(start: u32, count: u32, stride: u32) -> i32 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(solver) = s.solver.as_mut() else {
            return -2;
        };
        let stride = u64::from(stride.max(1));
        for i in 0..count.min(i32::MAX as u32) {
            let counter = u64::from(start) + u64::from(i) * stride;
            if solver.solves(counter) {
                return i as i32;
            }
        }
        -1
    })
}

/// Hash one counter into the output buffer: 0, or -2 if no challenge is
/// loaded.
#[unsafe(no_mangle)]
pub extern "C" fn hash(counter: u32) -> i32 {
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let Some(solver) = s.solver.as_mut() else {
            return -2;
        };
        let out = solver.hash(u64::from(counter));
        s.output = out;
        0
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use satd_site_pow::{Challenge, MAC_LEN, Work};

    #[test]
    fn the_interface_solves_as_the_library_does() {
        let text = Challenge {
            network: "regtest".into(),
            height: 1,
            block_hash: [1; 32],
            nonce: [2; 16],
            work: Work {
                memory_kib: 64,
                iterations: 1,
                difficulty: 32,
            },
        }
        .encode(&[4; MAC_LEN]);
        assert_eq!(search(0, 1, 1), -2, "nothing loaded yet");
        let buf = input();
        // SAFETY: `input` points at INPUT_MAX bytes and the text is shorter.
        unsafe { std::ptr::copy_nonoverlapping(text.as_ptr(), buf, text.len()) };
        assert_eq!(load(text.len() as u32), 0);
        let found = search(0, 10_000, 1);
        assert!(found >= 0);
        let signed = Signed::decode(&text).unwrap();
        let mut solver = Solver::new(&signed).unwrap();
        assert_eq!(solver.search(0, 10_000, 1), Some(found as u64));
        assert_eq!(hash(found as u32), 0);
        // SAFETY: `output` points at HASH_LEN bytes.
        let out = unsafe { std::slice::from_raw_parts(output(), HASH_LEN) };
        assert_eq!(out, solver.hash(found as u64));
        assert_eq!(load(INPUT_MAX as u32 + 1), -1);
        assert_eq!(load(3), -2);
    }
}
