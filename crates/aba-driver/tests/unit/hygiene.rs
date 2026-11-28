//! Hygiene: a name a macro's template defines belongs to that one
//! expansion, so it never hides a name where the macro is used, and is
//! never hidden by one. Names the template only uses, and names the caller
//! passes in, mean what they mean where the macro is used.

use aba_driver::session::Outcome;

use crate::support::{failure, run};

/// The value and type of a run's last form.
fn last(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text.lines().last().unwrap_or("").to_string()
}

#[test]
fn a_def_in_a_template_does_not_hide_the_callers_name() {
    let source = r#"(defmacro my-or [a b] `(do (def t ,a) (if t t ,b)))
(def t true)
(my-or false t)"#;
    assert_eq!(last(source), "true:bool");
}

#[test]
fn every_way_a_template_binds_a_name_is_its_own() {
    for (source, value) in [
        (
            "(defmacro bump [x] `(do (var n 1) (set! n (+ n ,x)) n))
(def n 10)
(bump n)",
            "11:i64",
        ),
        (
            "(defmacro add-to [x] `(do (def add (fn [n:i64] (+ n ,x))) (add 1)))
(def n 5)
(add-to n)",
            "6:i64",
        ),
        (
            "(defmacro plus-inner [opt e] `(match ,opt (Some x) (+ x ,e) None 0))
(def x 100)
(plus-inner (Some 1) x)",
            "101:i64",
        ),
        (
            "(defmacro sum-of [n e] `(do (var total 0) (for [i 0 ,n] (set! total (+ total ,e))) total))
(def i 5)
(sum-of 3 i)",
            "15:i64",
        ),
        (
            "(defmacro count-of [xs e] `(do (var c 0) (each [x ,xs] (set! c (+ c ,e))) c))
(def x 2)
(count-of [7 8 9] x)",
            "6:i64",
        ),
        (
            "(defmacro take-or [ch e] `(select [v (take! ,ch)] (+ v ,e) _ 0))
(def ch:Chan<i64> (chan 1))
(send! ch 1)
(def v 10)
(take-or ch v)",
            "11:i64",
        ),
    ] {
        assert_eq!(last(source), value, "{source}");
    }
}

#[test]
fn a_name_stays_the_templates_through_another_macro() {
    // `let` turns the template's `tmp` into a def; it is still the template's
    let source = r#"(defmacro add-tmp [x] `(let [tmp 1] (+ tmp ,x)))
(def tmp 10)
(add-tmp tmp)"#;
    assert_eq!(last(source), "11:i64");
}

#[test]
fn a_name_the_caller_passes_in_is_bound_for_the_caller() {
    let source = r#"(defmacro with-one [name & body] `(do (def ,name 1) ,@body))
(with-one k (+ k 1))"#;
    assert_eq!(last(source), "2:i64");
}

#[test]
fn a_top_level_def_a_macro_makes_is_visible() {
    let source = r#"(defmacro defzero [] `(def zero 0))
(defzero)
zero"#;
    assert_eq!(last(source), "0:i64");
}

#[test]
fn a_name_a_template_only_uses_means_what_it_means_where_used() {
    let source = r#"(def limit 3)
(defmacro over-limit [x] `(> ,x limit))
(over-limit 5)"#;
    assert_eq!(last(source), "true:bool");
}

#[test]
fn an_error_names_a_templates_own_name_as_it_was_written() {
    let found = failure("(defmacro m [] `(do (def q 1) (set! q 2)))\n(m)");
    assert_eq!(found.headline, "`q` cannot change");
    let help = found.help.clone().unwrap_or_default();
    assert!(help.contains("(var q ...)"), "{help}");
}
