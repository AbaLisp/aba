//! How the cost of checking and running grows with the size of a program:
//! each test times a small case and a large one, and says how much slower
//! the large one may be. A cost that grows faster than it should fails by
//! a wide margin, so the limits are loose.

use std::time::{Duration, Instant};

use aba_driver::session::{Outcome, with_big_stack};

use crate::support::session;

/// Each case is timed this many times, and the quickest counts: the
/// others were slowed by something else the machine was doing.
const TRIES: usize = 3;

/// How long `timed` takes in a session that has run `setup`.
fn quickest(setup: &str, timed: &str) -> Duration {
    let (setup, timed) = (setup.to_string(), timed.to_string());
    with_big_stack(move || {
        let once = || {
            let mut session = session();
            let mut failures = String::new();
            let mut note = |event| failures.push_str(&format!("{event:?}\n"));
            assert_eq!(session.run(&setup, &mut note), Outcome::Ran, "{failures}");
            let start = Instant::now();
            let outcome = session.run(&timed, &mut note);
            let took = start.elapsed();
            assert_eq!(outcome, Outcome::Ran, "{failures}");
            took
        };
        (0..TRIES).map(|_| once()).min().expect("TRIES is not 0")
    })
}

/// Struct contracts `W0` to `W<levels>`, each holding four of the one
/// before, then a function that reads a field of the last a hundred times.
fn nested_structs(levels: usize) -> (String, String) {
    const READS: usize = 100;
    let mut contracts = "(contract W0 (struct [v:i64]) \"W.\")\n".to_string();
    for level in 1..=levels {
        let inner = level - 1;
        contracts.push_str(&format!(
            "(contract W{level} (struct [a:W{inner} b:W{inner} c:W{inner} d:W{inner}]) \"W.\")\n"
        ));
    }
    let reads: String = (0..READS)
        .map(|i| format!("(def x{i} (clone (get w :a)))\n"))
        .collect();
    let function = format!("(contract read [W{levels}] i64 \"R.\")\n(def read (fn [w]\n{reads}0))");
    (contracts, function)
}

#[test]
fn checking_a_use_of_a_struct_does_not_walk_every_field_inside_it_again() {
    const SHALLOW: usize = 4;
    const DEEP: usize = 7;
    // four fields a level: walking them all is 64 times the work
    const MOST_TIMES_SLOWER: u32 = 8;
    let (contracts, function) = nested_structs(SHALLOW);
    let shallow = quickest(&contracts, &function);
    let (contracts, function) = nested_structs(DEEP);
    let deep = quickest(&contracts, &function);
    assert!(
        deep <= shallow * MOST_TIMES_SLOWER,
        "{shallow:?} for {SHALLOW} levels, {deep:?} for {DEEP}"
    );
}

/// A function that builds a vector of `items` items by handing it from
/// call to call, each adding one, and the form that builds forty of them.
fn handed_on(items: usize) -> (String, String) {
    let functions = r#"(contract add [own Vector<i64> i64] Vector<i64> "Adds one item.")
(def add (fn [v x] (var w v) (push! w x) w))
(contract build [own Vector<i64> i64] Vector<i64> "Adds n items, one a call.")
(def build (fn [v n] (if (== n 0) v (build (add v n) (- n 1)))))"#;
    let build = format!(
        "(var total:usize 0)\n(var round 0)\n(while (< round 40)\n  \
         (set! total (+ total (len (build [] {items}))))\n  (set! round (+ round 1)))"
    );
    (functions.to_string(), build)
}

#[test]
fn a_vector_handed_from_call_to_call_is_not_copied_at_each_one() {
    const FEW: usize = 500;
    const MANY: usize = 4_000;
    // eight times the items: copied at each call, that is 64 times the work
    const MOST_TIMES_SLOWER: u32 = 20;
    let (functions, build) = handed_on(FEW);
    let few = quickest(&functions, &build);
    let (functions, build) = handed_on(MANY);
    let many = quickest(&functions, &build);
    assert!(
        many <= few * MOST_TIMES_SLOWER,
        "{few:?} for {FEW} items, {many:?} for {MANY}"
    );
}

/// `n` functions, each calling the one before.
fn chain(n: usize) -> String {
    let mut source = "(contract g0 [i64] i64 \"G.\")\n(def g0 (fn [x] x))\n".to_string();
    for i in 1..n {
        let below = i - 1;
        source.push_str(&format!(
            "(contract g{i} [i64] i64 \"G.\")\n(def g{i} (fn [x] (g{below} x)))\n"
        ));
    }
    source
}

#[test]
fn defining_a_chain_of_calls_takes_linear_time() {
    // what each function reaches, kept whole for each, is quadratic in
    // the chain or worse
    const SMALL: usize = 500;
    const LARGE: usize = 2_000;
    const MOST_TIMES_SLOWER: u32 = 12;
    let small = quickest("", &chain(SMALL));
    let large = quickest("", &chain(LARGE));
    assert!(
        large <= small * MOST_TIMES_SLOWER,
        "{small:?} for {SMALL}, {large:?} for {LARGE}"
    );
}
