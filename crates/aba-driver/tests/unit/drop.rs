//! Drop: a type says what happens when a value of it goes away, and the
//! value is dropped exactly once, when its owner's scope ends, on every
//! path out of it. A value that moved is dropped by its new owner.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::{Colour, Kind};
use aba_driver::session::{Outcome, Session, with_big_stack};

use crate::support::{failure, run, run_steps};

/// A type whose drop says its name.
const NOISY: &str = r#"(contract Noisy (struct [name:str]) "Says when it goes.")
(impl Drop Noisy
  (defn drop! [n] (do (print "drop") (print " ") (println (show (get n :name))))))
"#;

/// `NOISY` with no library: its drop written with `def` and `fn`.
const NOISY_CORE: &str = r#"(use aba/io)
(contract Noisy (struct [name:str]) "Says when it goes.")
(impl Drop Noisy
  (def drop! (fn [n] (do (print "drop") (print " ") (println (show (get n :name)))))))
"#;

/// The lines a run printed with `print`: those that do not echo a form.
fn printed(source: &str) -> Vec<String> {
    let ran = run(&format!("{NOISY}{source}"));
    assert_eq!(ran.outcome, Outcome::Ran, "{source}\n{}", ran.text);
    crate::support::printed_lines(&ran.events)
}

#[test]
fn a_blocks_values_drop_at_its_end_last_made_first() {
    assert_eq!(
        printed(
            "(do (def a (Noisy :name \"a\")) (def b (Noisy :name \"b\")) (println \"in\"))\n(println \"after\")"
        ),
        ["in", "drop b", "drop a", "after"]
    );
    assert_eq!(
        printed(
            "(contract work [] nil \"W.\")\n(defn work [] (def x (Noisy :name \"x\")) (println \"body\"))\n(work)"
        ),
        ["body", "drop x"]
    );
}

#[test]
fn a_value_that_moved_is_dropped_by_its_new_owner_once() {
    assert_eq!(
        printed(
            "(contract take [own Noisy] nil \"T.\")
(defn take [n] (do (print \"took\") (print \" \") (println (show (get n :name)))))
(do (def a (Noisy :name \"a\")) (take a) (println \"after take\"))"
        ),
        ["took a", "drop a", "after take"]
    );
    assert_eq!(
        printed(
            "(do (var v [(Noisy :name \"1\")]) (match (pop! v) (Some n) (do (print \"popped\") (print \" \") (println (show (get n :name)))) None nil) (println \"end\"))"
        ),
        ["popped 1", "drop 1", "end"]
    );
}

#[test]
fn every_way_out_of_a_scope_drops_what_it_held() {
    let early = "(contract early [bool] i64 \"E.\")
(defn early [stop] (def a (Noisy :name \"a\")) (if stop (return 1) nil) (println \"went on\") 2)
";
    assert_eq!(printed(&format!("{early}(early true)")), ["drop a"]);
    assert_eq!(
        printed(&format!("{early}(early false)")),
        ["went on", "drop a"]
    );
    assert_eq!(
        printed(
            "(var i 0)
(loop
  (set! i (+ i 1))
  (if (< 3 i) (break) nil)
  (def n (Noisy :name \"c\"))
  (if (== i 2) (continue) nil)
  (println \"round\"))"
        ),
        ["round", "drop c", "drop c", "round", "drop c"]
    );
}

#[test]
fn set_drops_the_old_value_and_a_thrown_away_one_drops_at_once() {
    assert_eq!(
        printed(
            "(do (var a (Noisy :name \"old\")) (set! a (Noisy :name \"new\")) (println \"set\"))"
        ),
        ["drop old", "set", "drop new"]
    );
    assert_eq!(
        printed("(do (Noisy :name \"temp\") (println \"next\"))"),
        ["drop temp", "next"]
    );
}

#[test]
fn a_holder_drops_itself_then_what_it_holds() {
    assert_eq!(
        printed(
            "(contract Pair (struct [left:Noisy right:Noisy]) \"Two.\")
(impl Drop Pair (defn drop! [p] (println \"drop pair\")))
(do (def p (Pair :left (Noisy :name \"l\") :right (Noisy :name \"r\"))) nil)"
        ),
        ["drop pair", "drop l", "drop r"]
    );
    assert_eq!(
        printed("(do (def v [(Noisy :name \"1\") (Noisy :name \"2\")]) nil)"),
        ["drop 1", "drop 2"]
    );
}

#[test]
fn top_level_values_drop_when_the_program_ends_or_are_cleared() {
    let ran = with_big_stack(|| {
        let mut session = Session::new();
        let mut events = Vec::new();
        let source = format!(
            "{NOISY_CORE}(def a (Noisy :name \"a\"))\n(def b (Noisy :name \"b\"))\n(println \"last\")"
        );
        let outcome = session.run(&source, &mut |e| events.push(e));
        session.finish(&mut |e| events.push(e));
        let lines = crate::support::printed_lines(&events);
        let text: Vec<String> = events
            .iter()
            .map(|e| session.render(e, Colour::Off))
            .collect();
        (outcome, lines, text.join("\n"))
    });
    assert_eq!(ran.0, Outcome::Ran, "{}", ran.2);
    assert_eq!(ran.1, ["last", "drop b", "drop a"]);
    let steps = run_steps(&[NOISY, "(def g (Noisy :name \"g\"))", "(clear g)"]);
    assert!(
        crate::support::printed_lines(&steps[2].events).contains(&"drop g".to_string()),
        "{}",
        steps[2].text
    );
}

#[test]
fn a_fn_takes_a_value_that_needs_dropping_when_nothing_names_it_again() {
    // as Rust's `move || ...`: the fn owns it, and drops it when it goes
    let source = format!(
        "{NOISY}(contract f [own Noisy] (fn [] nil) \"F.\")\n(defn f [n] (fn [] (println (show (get n :name)))))\n(contract run [] nil \"R.\")\n(defn run [] (def g (f (Noisy :name \"n\"))) (g))\n(run)"
    );
    let result = crate::support::run(&source);
    assert_eq!(result.outcome, Outcome::Ran, "{}", result.text);
}

#[test]
fn a_part_a_pattern_leaves_unnamed_drops_with_the_whole() {
    // as Rust's `match v.pop() { Some(_) => .., None => .. }`
    let lines = printed(
        "(var v [(Noisy :name \"1\")])\n(match (pop! v) (Some _) nil None nil)\n(println \"end\")",
    );
    assert_eq!(lines, ["drop 1", "end"]);
}

#[test]
fn a_value_that_needs_dropping_is_never_copied() {
    for (source, code) in [
        (
            "(contract id [Noisy] Noisy \"I.\")\n(defn id [n] n)",
            Code::UseAfterMove,
        ),
        ("(def ch:Chan<Noisy> (chan))", Code::BadForm),
        // drop! runs by itself
        ("(def a (Noisy :name \"a\"))\n(drop! a)", Code::BadForm),
        // a Copy value is never dropped, so it cannot say how
        (
            "@(derive Copy) (contract P (struct [x:i64]) \"P.\")\n(impl Drop P (defn drop! [p] nil))",
            Code::CopyNotAllowed,
        ),
    ] {
        let found = failure(&format!("{NOISY}{source}"));
        assert_eq!(
            found.kind,
            Kind::Error(code),
            "{source}\n{}",
            found.headline
        );
    }
}

#[test]
fn a_set_through_a_ref_mut_drops_the_old_value() {
    assert_eq!(
        printed(
            r#"(contract slot! [mut Noisy] Ref<mut Noisy> "The value, to change.")
(defn slot! [n] n)
(contract f [] nil "set! through a Ref<mut>.")
(defn f []
  (var a (Noisy :name "old"))
  (def r (slot! a))
  (set! r (Noisy :name "new"))
  (println "set"))
(f)"#
        ),
        ["drop old", "set", "drop new"]
    );
}

#[test]
fn a_value_made_in_an_argument_drops_when_a_later_one_leaves() {
    // as Rust drops the temporaries of a call that never happens
    let printed = printed(
        r#"(contract two [own Noisy i64] nil "Takes a Noisy and a number.")
(defn two [n i] nil)
(contract parse [bool] Option<i64> "Some or None.")
(defn parse [b] (if b (Some 1) None))
(contract by-return [] nil "return in a later argument.")
(defn by-return [] (two (Noisy :name "return") (return nil)) nil)
(by-return)
(contract by-try [] Option<i64> "try in a later argument.")
(defn by-try [] (two (Noisy :name "try") (try (parse false))) (Some 1))
(by-try)
(contract by-break [] nil "break in a later argument.")
(defn by-break [] (loop (two (Noisy :name "break") (break))) nil)
(by-break)
(contract in-vector [] nil "return inside a vector literal.")
(defn in-vector [] (def v [(Noisy :name "vector") (return nil)]) nil)
(in-vector)
(contract Pair (struct [a:Noisy b:i64]) "A Noisy and a number.")
(contract in-struct [] nil "return inside a struct literal.")
(defn in-struct [] (def p (Pair :a (Noisy :name "struct") :b (return nil))) nil)
(in-struct)
(contract by-call [] nil "No early exit: the call takes it.")
(defn by-call [] (two (Noisy :name "taken") 1) (println "after"))
(by-call)"#,
    );
    assert_eq!(
        printed,
        [
            "drop return",
            "drop try",
            "drop break",
            "drop vector",
            "drop struct",
            "drop taken",
            "after"
        ]
    );
}

#[test]
fn a_name_read_in_an_argument_before_one_that_leaves_drops_once() {
    let printed = printed(
        r#"(contract look [Noisy i64] nil "Reads a Noisy.")
(defn look [n i] nil)
(contract eat [own Noisy i64] nil "Takes a Noisy.")
(defn eat [n i] nil)
(contract f [] nil "a is read, then f returns.")
(defn f [] (def a (Noisy :name "read")) (look a (return nil)) nil)
(f)
(contract g [] nil "b is given away, then g returns.")
(defn g [] (def b (Noisy :name "moved")) (eat b (return nil)) nil)
(g)"#,
    );
    assert_eq!(printed, ["drop read", "drop moved"]);
}

#[test]
fn what_a_paused_dread_holds_drops_when_the_dread_goes() {
    // as Rust drops a future it never polls again: its live locals drop
    let printed = printed(
        r#"(def d (dread (fn [] (def n (Noisy :name "top")) (yield) nil)))
(resume d)
(clear d)
(println "cleared")
(contract inner [] nil "Pauses one call deep.")
(defn inner [] (def m (Noisy :name "deep")) (yield) nil)
(contract f [] nil "A dread made and paused in a function.")
(defn f []
  (def e (dread (fn [] (def n (Noisy :name "outer")) (inner) nil)))
  (resume e)
  nil)
(f)
(println "end")
(def done (dread (fn [] (def n (Noisy :name "finished")) nil)))
(resume done)"#,
    );
    assert_eq!(
        printed,
        [
            "drop top",
            "cleared",
            "drop deep",
            "drop outer",
            "end",
            "drop finished"
        ]
    );
}

#[test]
fn a_value_made_in_place_and_only_read_is_dropped_once_when_its_form_ends() {
    // as Rust's `look(&Noisy { .. })`: the value lasts while it is read,
    // and is dropped as the statement ends
    let result = run(&format!(
        r#"{NOISY}
(contract look [Noisy] usize "Reads it.")
(defn look [n] (len (get n :name)))
(contract f [] nil "Makes two only to read them.")
(defn f []
  (println (show (look (Noisy :name "one"))))
  (println (show (+ (look (Noisy :name "two")) 1)))
  (println "end of f"))
(f)
(println (show (look (Noisy :name "top"))))
(println "end")"#
    ));
    assert_eq!(result.outcome, Outcome::Ran, "{}", result.text);
    assert_eq!(
        crate::support::printed_lines(&result.events),
        [
            "3", "drop one", "4", "drop two", "end of f", "3", "drop top", "end"
        ]
    );
}

#[test]
fn a_top_level_name_cannot_keep_a_borrow_of_a_value_made_in_place() {
    // the value is dropped when the form ends, and the name would outlive it
    let source = format!(
        r#"{NOISY}
(contract name-of [Ref<Noisy>] Ref<str> "Its name, lent.")
(defn name-of [n] (get n :name))
(def r (name-of (Noisy :name "temp")))
(println r)"#
    );
    assert_eq!(
        failure(&source).kind,
        Kind::Error(Code::BorrowConflict),
        "{}",
        run(&source).text
    );
}

#[test]
fn a_value_with_a_drop_is_lent_from_inside_another_and_dropped_once() {
    // an item, a field, the items gone over and what an Option holds are
    // read where they are: nothing is copied, so each drops once, with
    // its owner
    let result = run(&format!(
        r#"{NOISY}
(contract Holder (struct [n:Noisy all:Vector<Noisy>]) "Holds some.")
(contract report [Holder Option<Noisy>] nil "Reads what it was lent.")
(defn report [h o]
  (each [n (get h :all)] (println (get n :name)))
  (match (get (get h :all) 0) (Some n) (println (get n :name)) None nil)
  (println (get (get h :n) :name))
  (def one:Ref<Noisy> (get h :n))
  (println (get one :name))
  (match o (Some n) (println (get n :name)) None (println "none"))
  (println "read"))
(contract f [] nil "Makes them, lends them, and lets them go.")
(defn f []
  (def h (Holder :n (Noisy :name "n") :all [(Noisy :name "a") (Noisy :name "b")]))
  (def o (Some (Noisy :name "o")))
  (report h o)
  (println "end of f"))
(f)
(println "end")"#
    ));
    assert_eq!(result.outcome, Outcome::Ran, "{}", result.text);
    assert_eq!(
        crate::support::printed_lines(&result.events),
        [
            "a", "b", "a", "n", "n", "o", "read", "end of f", "drop o", "drop n", "drop a",
            "drop b", "end"
        ]
    );
}

#[test]
fn a_type_with_a_drop_that_holds_itself_is_dropped_all_the_way_down() {
    // each value's `drop!` runs, then what it holds is dropped, at every
    // depth: through a vector, an Option and a variant's own case
    let result = run(
        r#"(contract Tree (struct [n:i64 kids:Vector<Tree>]) "A tree that says when it is dropped.")
(impl Drop Tree (defn drop! [t] (println (show (get t :n))) nil))
(contract Link (struct [n:i64 next:Option<Link>]) "A chain that says when it is dropped.")
(impl Drop Link (defn drop! [l] (println (show (get l :n))) nil))
(contract List (variant Nil (Cons i64 List)) "A list that says when it is dropped.")
(impl Drop List
  (defn drop! [l]
    (match l (List/Cons n _) (println (show n)) List/Nil (println "nil"))
    nil))
(contract Res (struct [name:str]) "A resource.")
(impl Drop Res (defn drop! [r] (println (get r :name)) nil))
(contract Shelf (variant Bare (Holding Res i64)) "A shelf that says when it goes.")
(impl Drop Shelf (defn drop! [s] (println "shelf") nil))
(contract f [] nil "Makes them and lets them go.")
(defn f []
  (def shelf (Shelf/Holding (Res :name "held") 1))
  (def list (List/Cons 31 (List/Cons 32 List/Nil)))
  (def link (Link :n 21 :next (Some (Link :n 22 :next (Some (Link :n 23 :next None))))))
  (def tree (Tree :n 11 :kids [(Tree :n 12 :kids [(Tree :n 13 :kids [(Tree :n 14 :kids [])])])]))
  (println "end"))
(f)"#,
    );
    assert_eq!(result.outcome, Outcome::Ran, "{}", result.text);
    assert_eq!(
        crate::support::printed_lines(&result.events),
        [
            "end", "11", "12", "13", "14", "21", "22", "23", "31", "32", "nil", "shelf", "held"
        ]
    );
}

#[test]
fn a_value_made_for_a_condition_is_dropped_before_the_branch_runs() {
    // as Rust drops the temporaries of an `if`'s condition, and of each
    // side of an `and`, once it is worked out
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/accepted");
    let file = "r09b-value-made-for-an-if-condition-dropped-after-the-branch.aba";
    let source = std::fs::read_to_string(format!("{dir}/{file}")).expect("a readable program");
    let result = run(&source);
    assert_eq!(result.outcome, Outcome::Ran, "{}", result.text);
    assert_eq!(
        crate::support::printed_lines(&result.events),
        [
            "drop a", "in", "--", "drop c", "drop d", "1", "--", "drop a1", "drop a2", "in", "--",
            "drop L", "body", "drop L", "body", "end"
        ]
    );
}

// A fn made with `own` takes a value that has a `drop!`, and drops it
// when the fn itself is dropped, as a Rust `move` closure does. Its type
// is a `(fn own ..)`, and it has one holder
#[test]
fn a_fn_made_with_own_drops_what_it_took() {
    assert_eq!(
        printed(
            r#"(contract run [own (fn own [] usize)] usize "Calls a fn it took, and drops it.")
(defn run [f] (f))
(contract maker [str] (fn own [] usize) "A fn that owns a Noisy.")
(defn maker [name] (def n (Noisy :name (clone name))) (fn own [] (len (get n :name))))
(contract f [] nil "Runs.")
(defn f []
  (def kept (maker "kept"))
  (println (show (run (maker "given"))))
  (println (show (kept)))
  (println "end"))
(f)"#
        ),
        ["drop given", "5", "4", "end", "drop kept"]
    );
    // it is not copied
    let source = "(contract f [] nil \"F.\")\n(defn f [] (def n (Noisy :name \"n\")) (def g (fn own [] (len (get n :name)))) (def h (clone g)) nil)";
    let found = failure(&format!("{NOISY}{source}"));
    assert_eq!(
        found.kind,
        Kind::Error(Code::UseAfterMove),
        "{source}\n{}",
        found.headline
    );
    // any fn type holds it, as any Rust holder of a closure drops it: the
    // fn goes when the call that took it ends
    let lines = printed(
        "(contract call [own (fn [] usize)] usize \"C.\")\n(defn call [k] (k))\n(contract f [] nil \"F.\")\n(defn f [] (def n (Noisy :name \"n\")) (println (show (call (fn own [] (len (get n :name)))))) nil)\n(f)",
    );
    assert_eq!(lines, ["drop n", "1"]);
    // a woven fn drops what it owns when it ends, as a Rust thread drops
    // its closure
    let lines = printed(
        "(contract f [] nil \"F.\")\n(defn f [] (def n (Noisy :name \"n\")) (weave (fn own [] (println (get n :name)) nil)) nil)\n(f)\n(println \"end\")",
    );
    assert_eq!(lines, ["n", "drop n", "end"]);
}

// A part whose value has a `drop!`, set with `put!`: the old value is
// dropped as the new one goes in, once, as Rust's `v[0] = mk("c")` does.
// `replace!` gives the old one back, and whoever takes it drops it
#[test]
fn a_part_with_a_drop_is_dropped_when_it_is_put_over() {
    let lines = printed(
        r#"(contract N (struct [name:str]) "Says when it is dropped.")
(impl Drop N (defn drop! [n] (print "drop ") (println (get n :name)) nil))
(contract mk [str] N "Makes one.")
(defn mk [s] (N :name (clone s)))
(contract Holder (struct [slot:Option<N> items:Vector<N>]) "Holds some.")
(contract main [] nil "Runs.")
(defn main []
  (var h (Holder :slot (Some (mk "slot")) :items [(mk "a") (mk "b")]))
  (put! (get h :items) 0 (mk "c"))
  (println "put")
  (def taken (replace! h :slot None))
  (println "taken")
  (put! h :items [])
  (println "end"))
(main)"#,
    );
    assert_eq!(
        lines,
        [
            "drop a",
            "put",
            "taken",
            "drop c",
            "drop b",
            "end",
            "drop slot"
        ]
    );
}
