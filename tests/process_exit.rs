// Copyright 2026 Stoolap Contributors
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

//! A process ends while its other threads allocate. Windows stops those
//! threads wherever they are, inside the allocator too, and runs the
//! exiting thread's thread-local destructors after that

use std::hint::black_box;
use std::process::{Child, Command, Stdio};
use std::sync::Barrier;
use std::time::{Duration, Instant};
use stoolap_jemalloc::Jemalloc;

#[global_allocator]
static GLOBAL: Jemalloc = Jemalloc::new();

/// Set in a child to how many microseconds its threads run before it exits
const CHILD: &str = "STOOLAP_JEMALLOC_EXIT_AFTER_US";
const RUNS: u64 = 400;
/// A child ends within milliseconds; one that takes this long hangs
const LIMIT: Duration = Duration::from_secs(20);
/// Hangs after which the answer is clear
const ENOUGH: u64 = 5;

/// More objects of each size than a thread's cache holds, so that most of
/// the work is done under the arena's locks
fn allocate_and_free() {
    for size in [16, 64, 256, 1024, 4096, 40_000] {
        let blocks: Vec<Vec<u8>> = (0..300).map(|_| Vec::with_capacity(size)).collect();
        drop(black_box(blocks));
    }
}

/// The child's part: more threads than arenas allocate, and the process
/// exits under them
fn exit_while_threads_allocate(after: Duration) -> ! {
    let threads = 4 * std::thread::available_parallelism().map_or(4, usize::from);
    let started: &'static Barrier = Box::leak(Box::new(Barrier::new(threads + 1)));
    for _ in 0..threads {
        std::thread::spawn(move || {
            allocate_and_free();
            started.wait();
            loop {
                allocate_and_free();
            }
        });
    }
    // Leaves objects in this thread's cache, which its exit flushes
    allocate_and_free();
    started.wait();
    let start = Instant::now();
    while start.elapsed() < after {
        std::hint::spin_loop();
    }
    std::process::exit(0);
}

/// Whether `child` ended by itself, and with success
fn ended(child: &mut Child) -> bool {
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            assert!(status.success(), "a child failed: {status}");
            return true;
        }
        if start.elapsed() > LIMIT {
            child.kill().unwrap();
            child.wait().unwrap();
            return false;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}

#[test]
fn a_process_ends_while_its_threads_allocate() {
    if let Ok(after) = std::env::var(CHILD) {
        exit_while_threads_allocate(Duration::from_micros(after.parse().unwrap()));
    }
    let this = std::env::current_exe().unwrap();
    let (mut ran, mut hung) = (0, 0);
    while ran < RUNS && hung < ENOUGH {
        let mut child = Command::new(&this)
            .args(["--exact", "a_process_ends_while_its_threads_allocate"])
            .env(CHILD, (ran * 37 % 2000).to_string())
            .stdout(Stdio::null())
            .spawn()
            .unwrap();
        ran += 1;
        hung += u64::from(!ended(&mut child));
    }
    assert_eq!(hung, 0, "{hung} of {ran} processes did not end");
}
