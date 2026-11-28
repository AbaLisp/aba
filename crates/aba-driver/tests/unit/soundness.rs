//! Soundness: programs the checker accepts never crash the evaluator, and
//! inputs of any size get a diagnostic, never a Rust panic. Each test here
//! started as a crash found in the November 2026 audit.

use std::time::{Duration, Instant};

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run, run_steps};

const AT: &str = r#"(contract at! [mut Vector<i64> usize] Ref<mut i64> "Item i, to change.")
(defn at! [v i] (get v i))"#;

fn ran(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text
}

fn panics(source: &str) -> String {
    let result = run(source);
    let diagnostic = failure(source);
    assert_eq!(diagnostic.kind, Kind::Panic, "{source}\n{}", result.text);
    result.text
}

fn rejected(source: &str, code: Code) -> String {
    let diagnostic = failure(source);
    assert_eq!(
        crate::support::borrow_class(diagnostic.kind),
        crate::support::borrow_class(Kind::Error(code)),
        "{source}"
    );
    run(source).text
}

// A `mut` argument is moved out of its place only when the call starts, so
// the other arguments still see it, and nothing is left empty when an
// argument leaves early.

#[test]
fn a_try_that_fails_in_an_argument_gives_the_lent_value_back() {
    let text = ran(r#"(var acc [1 2])
(contract add! [mut Vector<i64> i64] nil "Push n.")
(defn add! [x n] (push! x n) nil)
(contract parse [str] Result<i64 str> "Fake parse.")
(defn parse [s] (Err "bad"))
(contract step! [mut Vector<i64> str] Result<usize str> "Add a parsed number.")
(defn step! [to s] (add! to (try (parse s))) (Ok (len to)))
(println (show (step! acc "x")))
(push! acc 3)
(println (show acc))"#);
    assert!(text.contains(r#"(Err "bad")"#), "{text}");
    assert!(text.contains("[1 2 3]"), "{text}");
}

#[test]
fn a_return_in_an_argument_gives_the_lent_value_back() {
    let text = ran(r#"(var v [1 2])
(contract f! [mut Vector<i64> i64] nil "Push n.")
(defn f! [x n] (push! x n) nil)
(contract g! [mut Vector<i64>] i64 "Returns from inside an argument.")
(defn g! [w] (f! w (return 5)) 6)
(println (show (g! v)))
(push! v 3)
(println (show v))"#);
    assert!(text.contains("5\n"), "{text}");
    assert!(text.contains("[1 2 3]"), "{text}");
}

#[test]
fn a_later_argument_still_sees_a_lent_name() {
    let text = ran(r#"(var items:Vector<usize> [1 2])
(contract f! [mut Vector<usize> usize] nil "Push n.")
(defn f! [x n] (push! x n) nil)
(f! items (len items))
(println (show items))"#);
    assert!(text.contains("[1 2 2]"), "{text}");
}

#[test]
fn a_nested_call_may_lend_the_same_name_first() {
    let text = ran(r#"(var v:Vector<usize> [1 2])
(contract f! [mut Vector<usize> usize] nil "Push n.")
(defn f! [x n] (push! x n) nil)
(contract g! [mut Vector<usize>] usize "Push 7, give the length.")
(defn g! [x] (push! x 7) (len x))
(f! v (g! v))
(println (show v))"#);
    assert!(text.contains("[1 2 7 3]"), "{text}");
}

#[test]
fn a_callee_cannot_touch_the_global_it_was_lent() {
    // it cannot name the var at all, so it has only what it was lent
    let failed = failure(
        r#"(var v [1 2])
(contract f! [mut Vector<i64>] nil "Pushes on the global, not the parameter.")
(defn f! [x] (push! v 3) nil)
(f! v)"#,
    );
    assert_eq!(failed.kind, Kind::Error(Code::VarInFunction), "{failed:?}");
}

#[test]
fn a_global_cannot_be_lent_into_a_dread() {
    // a dread's fn cannot name the var, so it cannot pause holding it
    let failed = failure(
        r#"(var v [1 2])
(contract f! [mut Vector<i64>] nil "Yield, then push.")
(defn f! [x] (yield) (push! x 3) nil)
(def d (dread (fn [] (f! v))))
(resume d)
(push! v 9)"#,
    );
    // rustc's verdict: the dread's fn takes v, as Rust's `move` does, so
    // the push after it uses a moved value
    assert_eq!(failed.kind, Kind::Error(Code::UseAfterMove), "{failed:?}");
}

// `clear` refuses while a value or contract still has the type, and a
// redefinition never meets a copy made for the old one.

#[test]
fn clear_refuses_a_type_a_value_still_has() {
    let cases = [
        (
            r#"(contract P (struct [x:i64]) "One field.")
(def p (P :x 1))
(clear P)"#,
            "p",
        ),
        (
            r#"(contract D (enum [A B]) "Two names.")
(def d D/A)
(clear D)"#,
            "d",
        ),
        (
            r#"(contract V (variant (A i64) Empty) "A case or nothing.")
(def w (V/A 1))
(clear V)"#,
            "w",
        ),
        (
            r#"(contract P (struct [x:i64]) "One field.")
(contract f [P] i64 "Reads x.")
(clear P)"#,
            "f",
        ),
    ];
    for (source, user) in cases {
        let text = rejected(source, Code::ClearWhileUsed);
        assert!(text.contains(&format!("`{user}`")), "{source}\n{text}");
    }
}

#[test]
fn a_generic_function_redefined_after_clear_runs_its_new_body() {
    let text = ran(
        r#"(contract first<T> [Vector<T>] Option<Ref<T>> "The first item.")
(defn first [v] (get v 0))
(println (show (first [1 2])))
(clear first)
(contract first<T> [Vector<T>] usize "Now the length.")
(defn first [v] (len v))
(println (show (+ (first [1 2]) 1)))"#,
    );
    assert!(text.contains("(Some 1)"), "{text}");
    assert!(text.ends_with('3'), "{text}");
}

#[test]
fn a_generic_struct_redefined_after_clear_has_its_new_fields() {
    let text = ran(
        r#"(contract Stack<T> (struct [items:Vector<T>]) "One field.")
(def s (Stack :items [1]))
(println (show s))
(clear s)
(clear Stack)
(contract Stack<T> (struct [items:Vector<T> size:i64]) "Two fields.")
(println (show (Stack :items [1] :size 1)))"#,
    );
    assert!(text.contains(":size 1"), "{text}");
}

// A `Ref<mut T>` points into a parameter for exactly as long as the
// checker says, and goes nowhere it cannot be tracked.

#[test]
fn a_borrow_used_only_inside_a_nested_form_is_still_alive() {
    let uses = [
        "(println (show ((fn [] (+ r 1)))))",
        "(println (show (try (Some (+ r 1)))))",
        "(println (show (select [n (take! ch)] n _ (+ r 1))))",
    ];
    for use_ in uses {
        let source = format!(
            r#"{AT}
@static
(def ch:Chan<i64> (chan))
(contract f [] Option<i64> "Pops under a live borrow.")
(defn f []
  (var v [1 2 3])
  (def r (at! v 2))
  (pop! v)
  (pop! v)
  {use_}
  None)
(f)"#
        );
        rejected(&source, Code::BorrowConflict);
    }
}

#[test]
fn a_fn_cannot_capture_a_changeable_borrow() {
    rejected(
        &format!(
            r#"{AT}
(contract mk! [mut Vector<i64>] (fn [] i64) "A closure over a borrow.")
(defn mk! [v] (def r (at! v 0)) (fn [] (+ r 1)))
(var v [1 2 3])
(println (show ((mk! v))))"#
        ),
        Code::BadBorrow,
    );
}

#[test]
fn a_struct_field_may_be_a_changeable_borrow() {
    // as Rust's `struct Holder<'a> { r: &'a mut i64 }`: rustc follows it
    ran(r#"(contract Holder<^a> (struct [r:Ref<^a mut i64>]) "Holds a borrow.")"#);
}

#[test]
fn a_vector_holds_changeable_borrows_and_nothing_deeper_does() {
    // a vector of them is Rust's `Vec<&mut T>`; what it borrows cannot be
    // touched while the vector is used
    let cases = [format!(
        r#"{AT}
(contract f [] nil "Changes the vector the borrows point into.")
(defn f [] (var v [1 2 3]) (var rs [(at! v 2)]) (push! v 4) (len rs) nil)"#
    )];
    for source in cases {
        let found = crate::support::failure(&source);
        assert!(
            matches!(found.kind, Kind::Error(_)),
            "{source}\n{}",
            found.headline
        );
    }
    // held deeper, as Rust holds them: rustc follows them there too
    for held in [
        "Option<Vector<Ref<mut i64>>>",
        "Vector<Vector<Ref<mut i64>>>",
        "Vector<Option<Ref<mut i64>>>",
    ] {
        ran(&format!(
            "(contract f [{held}] nil \"Takes borrows deeper in.\")"
        ));
    }
}

#[test]
fn a_generic_struct_or_variant_may_hold_a_changeable_borrow() {
    const BOX: &str = r#"(contract Box<T> (struct [v:T]) "A box.")"#;
    const SLOT: &str = r#"(contract Slot<T> (variant (Full T) Gone) "Maybe a thing.")"#;
    let cases = [
        // written as a type
        format!(
            r#"{BOX}
(contract leak [] Box<Ref<mut i64>> "A boxed borrow.")"#
        ),
        format!(
            r#"{SLOT}
(contract leak [] Slot<Ref<mut i64>> "A borrow in a variant.")"#
        ),
        format!(
            r#"{BOX}
(contract Pair<T> (struct [a:T n:i64]) "Two things.")
(contract take [Pair<Box<Ref<mut i64>>>] nil "Takes a borrow two types down.")"#
        ),
        // asked for where a value is made
        format!(
            r#"{AT}
{BOX}
(var v [1 2 3])
(def b:Box<Ref<mut i64>> (Box :v (at! v 0)))"#
        ),
        format!(
            r#"{AT}
{SLOT}
(var v [1 2 3])
(def s:Slot<Ref<mut i64>> (Slot/Full (at! v 0)))"#
        ),
    ];
    // as Rust holds a borrow to change in any type: rustc follows it
    for source in cases {
        ran(&source);
    }
    // with no type asked for, the value is read through the borrow
    let text = ran(&format!(
        r#"{AT}
{BOX}
(var v [1 2 3])
(def b (Box :v (at! v 0)))
(push! v 4)
(println (show b))"#
    ));
    assert!(text.ends_with("(Box :v 1)"), "{text}");
}

#[test]
fn a_changeable_borrow_cannot_leave_the_block_that_made_what_it_points_into() {
    const GRAB: &str = r#"(contract grab! [mut Vector<i64>] Ref<mut Vector<i64>> "The whole vector, to change.")
(defn grab! [v] v)
(contract slot!<T> [mut T] Ref<mut T> "The value, to change.")
(defn slot! [x] x)
(contract g [] usize "Tries to keep a borrow of what a block made.")"#;
    let bodies = [
        // through a name made in the block
        "(def b (do (var w [1 2 3]) (def h (grab! w)) h)) (set! b [9]) 0",
        // as the block's own last form, with the same name outside
        "(var w [0]) (def b (do (var w [1 2 3]) (grab! w))) (set! b [9]) 0",
        // through a generic function
        "(def r (do (var q:usize 10) (slot! q))) (def t \"text\") (+ r 1)",
        // through a block inside the block
        "(def b (do (var w [1 2 3]) (do (def h (grab! w)) h))) (set! b [9]) 0",
        // from one branch of an if
        "(var v [0]) (def b (if true (do (var w [1 2 3]) (grab! w)) (grab! v))) (set! b [9]) 0",
        // as an argument
        "(len (do (var w [1 2 3]) (grab! w)))",
    ];
    for body in bodies {
        let source = format!("{GRAB}\n(defn g [] {body})\n(g)");
        rejected(&source, Code::BorrowConflict);
    }
    // a block may give a borrow of what was there before it
    let outside = [
        (
            "(var w [1 2 3]) (def b (do (def k 1) (grab! w))) (set! b [9 9]) (len w)",
            "2",
        ),
        (
            "(var q 10) (def r (do (def k 1) (slot! q))) (set! r 5) q",
            "5",
        ),
        (
            "(var w [1 2 3]) (def b (do (def k 1) (do (def h (grab! w)) h))) (set! b [9]) (len w)",
            "1",
        ),
    ];
    for (body, expected) in outside {
        let text = ran(&format!("{GRAB}\n(defn g [] {body})\n(println (show (g)))"));
        assert!(text.ends_with(expected), "{body}\n{text}");
    }
}

#[test]
fn a_borrow_returned_early_must_point_into_a_parameter() {
    rejected(
        &format!(
            r#"{AT}
(contract pick! [mut Vector<i64>] Ref<mut i64> "Item 0 of a local, early.")
(defn pick! [v]
  (var w [9])
  (if (> (len v) 0) (return (at! w 0)) nil)
  (get v 0))"#
        ),
        Code::BorrowConflict,
    );
}

#[test]
fn a_fn_without_a_contract_cannot_give_a_changeable_borrow() {
    rejected(
        &format!(
            r#"{AT}
(def r ((fn [] (var w [1 2 3]) (at! w 2))))"#
        ),
        Code::BadBorrow,
    );
}

#[test]
fn a_borrowed_vector_parameter_reads_through_its_borrow() {
    let text = ran(
        r#"(contract head! [Ref<mut Vector<i64>>] Ref<i64> "The first item.")
(defn head! [r] (get r 0))
(contract at-all! [mut Vector<i64>] Ref<mut Vector<i64>> "The whole vector, to change.")
(defn at-all! [v] v)
(contract first! [mut Vector<i64>] i64 "Borrows, then reads the head.")
(defn first! [v] (head! (at-all! v)))
(var v [4 5])
(println (show (first! v)))"#,
    );
    assert!(text.ends_with('4'), "{text}");
}

#[test]
fn a_top_level_value_partly_lent_to_a_paused_call_cannot_be_touched() {
    // the top-level code lends item 2 to a call that waits; an abaism
    // cannot name the vector the item is away from, to shrink, replace or
    // read it
    for touch in [
        "(pop! g) (pop! g)",
        "(set! g [7 8 9 10])",
        "(println (show (len g)))",
    ] {
        let source = format!(
            r#"{AT}
(var g [1 2 3])
@static
(def ch:Chan<i64> (chan))
(contract bump! [mut i64] nil "Waits, then adds one.")
(defn bump! [n] (take! ch) (set! n (+ n 1)) nil)
(weave (fn [] {touch} (send! ch 1)))
(do (def r (at! g 2)) (bump! r))"#
        );
        let failed = failure(&source);
        assert_eq!(
            failed.kind,
            // rustc's verdict: the woven fn takes g, as Rust's `move`
            // does, so the lend after it uses a moved value
            Kind::Error(Code::UseAfterMove),
            "{touch}\n{failed:?}"
        );
    }
    // left alone, the item comes back changed
    let text = ran(&format!(
        r#"{AT}
(var g [1 2 3])
@static
(def ch:Chan<i64> (chan))
(contract bump! [mut i64] nil "Waits, then adds one.")
(defn bump! [n] (take! ch) (set! n (+ n 1)) nil)
(weave (fn [] (send! ch 1)))
(do (def r (at! g 2)) (bump! r))
(println (show g))"#
    ));
    assert!(text.ends_with("[1 2 4]"), "{text}");
}

// Inputs of any size get a diagnostic.

#[test]
fn the_reader_refuses_forms_nested_too_deep() {
    let depth = 12_000;
    let source = format!("{}1{}", "(".repeat(depth), ")".repeat(depth));
    rejected(&source, Code::TooDeep);
}

#[test]
fn a_type_nested_too_deep_is_refused() {
    // 100 is past the limit; 100,000 would take gigabytes to parse
    for depth in [100, 100_000] {
        let nested = format!("{}i64{}", "Option<".repeat(depth), ">".repeat(depth));
        rejected(&format!("(contract x {nested} \"Deep.\")"), Code::TooDeep);
        rejected(&format!("(def x:{nested} 1)"), Code::TooDeep);
    }
}

#[test]
fn a_macro_whose_output_keeps_growing_is_refused() {
    let started = Instant::now();
    rejected("(defmacro m [x] `(m [,x ,x])) (m 1)", Code::TooDeep);
    assert!(started.elapsed() < Duration::from_secs(10));
}

#[test]
fn checking_deeply_nested_arithmetic_takes_linear_time() {
    let depth = 9_000;
    let source = format!("{}1{} ", "(+ 1 ".repeat(depth), ")".repeat(depth));
    let started = Instant::now();
    let text = ran(&source);
    assert!(text.ends_with("9001:i64"), "{}", &text[text.len() - 40..]);
    let took = started.elapsed();
    // rustc builds the program too, and takes seconds of its own for one
    // nested this deep; a check that grew with the square would take
    // minutes
    assert!(took < Duration::from_secs(20), "took {took:?}");
}

#[test]
fn printing_a_value_nested_very_deep_stops_at_a_depth_instead_of_overflowing() {
    let text = ran(r#"(import aba/value)
(import aba/vector)
(var items:Vector<i64> [])
(for [i 0 100000] (push! items 0))
(def v (vector/fold items value/Value/Nil (fn [acc:value/Value x:i64] (value/Value/List [acc]))))
(println (show v))
(println (show (== v v)))"#);
    assert!(
        text.contains("..."),
        "{}",
        &text[text.len().saturating_sub(200)..]
    );
    assert!(
        text.ends_with("true"),
        "{}",
        &text[text.len().saturating_sub(200)..]
    );
}

#[test]
fn a_diagnostic_shows_only_the_part_of_a_long_line_around_the_error() {
    let padding = "x".repeat(2_000);
    // the checker blames the number, which does not fit the str
    let source = format!("(+ 100 \"a\") # {padding}");
    let text = rejected(&source, Code::WrongArgumentType);
    let longest = text.lines().map(str::len).max().unwrap_or(0);
    assert!(longest < 240, "longest line is {longest}:\n{text}");
    assert!(text.contains("100"), "{text}");
    assert!(text.contains("^^^"), "{text}");
}

#[test]
fn an_enum_with_no_names_is_reported_in_the_users_source() {
    let text = rejected(r#"(contract E (enum []) "Nothing.")"#, Code::BadForm);
    assert!(!text.contains("prelude"), "{text}");
    assert!(text.contains("input:1:"), "{text}");
}

#[test]
fn a_session_survives_each_soundness_failure_and_runs_on() {
    // an entry rustc refuses leaves nothing behind; the ones before it
    // stay
    let runs = run_steps(&[
        "(var v [1 2])",
        r#"(contract f! [mut Vector<i64>] nil "Pushes on the global.")
(defn f! [x] (push! v 3) nil)
(f! v)"#,
        "(push! v 4) v",
    ]);
    assert_eq!(runs[1].outcome, Outcome::Failed, "{}", runs[1].text);
    assert_eq!(runs[2].outcome, Outcome::Ran, "{}", runs[2].text);
    assert!(
        runs[2].text.ends_with("[1 2 4]:Vector<i64>"),
        "{}",
        runs[2].text
    );
}

/// Far more links than a 2 MiB stack has room to walk one call per link.
const DEEP_LINKS: usize = 300_000;

#[test]
fn a_deep_value_is_compared_hashed_and_dropped_without_a_deep_stack() {
    let source = format!(
        r#"@(derive Equal Hash)
(contract Chain (variant End (Link Chain)) "A chain of links.")
(var a:Vector<Chain> [Chain/End])
(var b:Vector<Chain> [Chain/End])
(for [i 0 {DEEP_LINKS}]
  (match (pop! a) (Some chain) (push! a (Chain/Link chain)) None nil)
  (match (pop! b) (Some chain) (push! b (Chain/Link chain)) None nil))
(do (print (show (== a b))) (print " ") (println (show (== (hash a) (hash b)))))
(println (show (match (pop! a) (Some _) "dropped" None "nothing")))
(println (show (== a b)))"#
    );
    // a small stack, as a thread an embedder made has: with_big_stack
    // would hide a walk that takes one call per link
    let printed = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || {
            let mut session = crate::support::session();
            let mut printed = Vec::new();
            let outcome = session.run(&source, &mut |event| {
                printed.push(event);
            });
            assert_eq!(outcome, Outcome::Ran);
            crate::support::printed_lines(&printed)
        })
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(printed, ["true true", "dropped", "false"]);
}

/// Runs `source` on a 2 MiB stack, as a thread an embedder made has, and
/// gives the lines it printed.
fn printed_on_a_small_stack(source: String) -> Vec<String> {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || {
            let mut session = crate::support::session();
            let mut printed = Vec::new();
            let outcome = session.run(&source, &mut |event| printed.push(event));
            assert_eq!(outcome, Outcome::Ran);
            crate::support::printed_lines(&printed)
        })
        .unwrap()
        .join()
        .unwrap()
}

#[test]
fn a_long_chain_through_iterators_channels_or_dreads_drops_without_a_deep_stack() {
    // each link holds the last through what `link` makes of it
    let chains = [
        ("Option<Items<Node>>", "(Node :rest (Some (iter [prev])))"),
        (
            "Option<Chan<Node>>",
            "(do (def ch:Chan<Node> (chan 1)) (send! ch prev) (Node :rest (Some ch)))",
        ),
    ];
    for (held, link) in chains {
        let source = format!(
            r#"(contract Node (struct [rest:{held}]) "A link that holds the last.")
(var v [(Node :rest None)])
(for [i 0 {DEEP_LINKS}]
  (match (pop! v) (Some prev) (push! v {link}) None nil))
(println (show (len v)))
(println (show (match (pop! v) (Some _) "dropped" None "nothing")))"#
        );
        assert_eq!(printed_on_a_small_stack(source), ["1", "dropped"], "{held}");
    }
    // each dread's fn holds the dread before it
    let source = format!(
        r#"(var v [(dread (fn [] 0))])
(for [i 0 {DEEP_LINKS}]
  (match (pop! v) (Some prev) (push! v (dread (fn [] (do (resume prev) 0)))) None nil))
(println (show (len v)))
(println (show (match (pop! v) (Some _) "dropped" None "nothing")))"#
    );
    assert_eq!(printed_on_a_small_stack(source), ["1", "dropped"], "dreads");
}

#[test]
fn an_alias_that_doubles_a_type_each_time_is_refused_quickly() {
    // 40 lines would name a type of 2^40 parts
    let mut source = String::from("(contract A0 (alias i64) \"level 0\")\n");
    for level in 1..=40 {
        let below = level - 1;
        source.push_str(&format!(
            "(contract A{level} (alias Result<A{below} A{below}>) \"level {level}\")\n"
        ));
    }
    let started = Instant::now();
    let diagnostic = failure(&source);
    assert_eq!(
        diagnostic.kind,
        Kind::Error(Code::BadForm),
        "{}",
        diagnostic.headline
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn one_macro_expansion_stops_at_the_form_budget_while_it_is_filled() {
    // 2,000 copies of a 50,000-form argument would be 100 million forms
    let holes = ",x ".repeat(2_000);
    let items = "1 ".repeat(50_000);
    let source = format!("(defmacro many [x] `(do {holes}))\n(many [{items}])");
    let started = Instant::now();
    let diagnostic = failure(&source);
    assert_eq!(
        diagnostic.kind,
        Kind::Error(Code::TooDeep),
        "{}",
        diagnostic.headline
    );
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
}

// A function with a contract and no `defn` has a slot with nothing in it.
// Calling it is a panic that says so, wherever its slot sits among the
// names made since.
#[test]
fn calling_a_function_with_a_contract_and_no_defn_is_a_clean_panic() {
    const CONTRACT: &str = r#"(contract f [] i64 "Give a number.")"#;
    for source in [
        format!("{CONTRACT} (f)"),
        // a name made after the contract used to make the call crash
        format!("{CONTRACT} (def x 1) (f)"),
    ] {
        let text = panics(&source);
        assert!(text.contains("this name has no value here"), "{text}");
    }
}

// A value given away leaves its place when it is given, whatever its type,
// so what holds it next is its only owner. The checker stops a later use;
// where it does not, the evaluator panics instead of crashing.

const NOISY: &str = r#"(contract Noisy (struct [name:str]) "Says when it is dropped.")
(impl Drop Noisy (defn drop! [n] (println "dropped")))
(contract eat [own Noisy] str "Takes a Noisy for good.")
(defn eat [n] (clone (get n :name)))"#;

const EAT_VECTOR: &str = r#"(contract eat-all [own Vector<i64>] usize "Takes a vector for good.")
(defn eat-all [v] (len v))"#;

#[test]
fn giving_away_a_name_with_a_contract_and_no_value_is_a_clean_panic() {
    let never_defined =
        format!("{NOISY}\n(contract missing Noisy \"Declared, never defined.\")\n(eat missing)");
    panics(&never_defined);
    assert_eq!(
        failure(&never_defined).headline,
        "this name has no value here"
    );
}

#[test]
fn a_form_that_gives_a_value_away_and_then_panics_leaves_it_where_it_was() {
    for (setup, give, again) in [
        (
            format!("{NOISY}\n(def a (Noisy :name \"a\"))"),
            "(do (eat a) (panic \"after the move\"))",
            "(eat a)",
        ),
        (
            format!("{EAT_VECTOR}\n(def a [1 2 3])"),
            "(do (eat-all a) (panic \"after the move\"))",
            "(len a)",
        ),
    ] {
        // a form that panics leaves nothing behind, so the value it gave
        // away is still there for the next
        let steps = run_steps(&[&setup, give, again]);
        assert_eq!(steps[0].outcome, Outcome::Ran, "{}", steps[0].text);
        assert_eq!(steps[1].outcome, Outcome::Failed, "{}", steps[1].text);
        assert_eq!(steps[2].outcome, Outcome::Ran, "{again}\n{}", steps[2].text);
    }
}

#[test]
fn a_form_that_panics_before_it_gives_a_value_away_still_has_it() {
    let setup = format!("{EAT_VECTOR}\n(def a [1 2 3])");
    let steps = run_steps(&[
        &setup,
        "(do (panic \"before the move\") (eat-all a))",
        "(len a)",
    ]);
    assert_eq!(steps[1].outcome, Outcome::Failed, "{}", steps[1].text);
    assert_eq!(steps[2].outcome, Outcome::Ran, "{}", steps[2].text);
    assert!(steps[2].text.ends_with("3:usize"), "{}", steps[2].text);
}

#[test]
fn a_use_of_a_moved_value_the_checker_let_through_is_not_a_crash() {
    // the set! in a loop that never runs makes the checker take x as there
    let source = format!(
        r#"{EAT_VECTOR}
(contract f [] usize "Reads x after giving it away.")
(defn f []
  (var x [1 2 3])
  (eat-all x)
  (while false (set! x [4]))
  (len x))
(f)"#
    );
    assert_eq!(run(&source).outcome, Outcome::Failed, "{source}");
}
