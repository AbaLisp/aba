//! Generic traits: a trait that takes types, `(trait Source<T> ...)`, given
//! by `(impl Source<i64> Counter ...)` and asked for by a bound,
//! `I:Source<i64>`. A type gives one instance of a generic trait, so a call
//! always knows which.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run};

const ITER: &str = r#"(trait Source<T>
  "Things that give items one at a time."
  (contract pull! [mut Self] Option<T>
    "The next item, or None when there are no more."))

(contract Counter (struct [n:i64 end:i64])
  "Counts up to end.")

(impl Source<i64> Counter
  (def pull! (fn [c]
    (if (< (get c :n) (get c :end))
      (do (put! c :n (+ (get c :n) 1)) (Some (get c :n)))
      None))))
"#;

const TOTAL: &str = r#"(contract total!<I:Source<i64>> [mut I] i64
  "The sum of every item.")
(def total! (fn [items]
  (do (var sum 0)
      (var going true)
      (while going
        (match (pull! items)
          (Some x) (set! sum (+ sum x))
          None (set! going false)))
      sum)))
"#;

const REPEAT: &str = r#"(contract Repeat<T> (struct [item:T times:i64])
  "One item, a number of times.")

(impl Source<T> Repeat<T> [T:Copy]
  (def pull! (fn [r]
    (if (> (get r :times) 0)
      (do (put! r :times (- (get r :times) 1)) (Some (get r :item)))
      None))))
"#;

/// The value and type of a run's last form.
fn last(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text.lines().last().unwrap_or("").to_string()
}

#[test]
fn a_call_uses_the_instance_its_type_gives() {
    let source = format!("{ITER}(var c (Counter :n 0 :end 3))\n(pull! c)\n(pull! c)");
    assert_eq!(last(&source), "(Some 2):Option<i64>");
}

#[test]
fn a_bound_names_the_instance_a_generic_function_needs() {
    let source = format!("{ITER}{TOTAL}(var c (Counter :n 0 :end 3))\n(total! c)");
    assert_eq!(last(&source), "6:i64");
}

#[test]
fn a_generic_type_gives_a_generic_trait_for_every_instance() {
    let source = format!("{ITER}{REPEAT}(var r (Repeat :item 'a' :times 2))\n(pull! r)");
    assert_eq!(last(&source), "(Some 'a'):Option<char>");
}

#[test]
fn a_bound_may_name_another_parameter_which_the_impl_works_out() {
    let source = format!(
        "{ITER}(contract first-of!<T I:Source<T>> [mut I] Option<T> \"The first item.\")
(def first-of! (fn [items] (pull! items)))
(var c (Counter :n 0 :end 3))
(first-of! c)"
    );
    assert_eq!(last(&source), "(Some 1):Option<i64>");
}

#[test]
fn generic_trait_mistakes_are_errors() {
    let cases = [
        // one instance of a generic trait per type
        (
            format!("{ITER}(impl Source<str> Counter (def pull! (fn [c] None)))"),
            Code::AlreadyDefined,
        ),
        // the trait's types are given, all of them
        (
            format!("{ITER}(impl Source Counter (def pull! (fn [c] None)))"),
            Code::UnknownType,
        ),
        (
            format!("{ITER}(contract f<I:Source> [I] i64 \"F.\")"),
            Code::UnknownType,
        ),
        (
            format!("{ITER}(impl Source<i64 str> Counter (def pull! (fn [c] None)))"),
            Code::UnknownType,
        ),
        // a bound asks for one instance: Repeat<char> gives Source<char>
        (
            format!("{ITER}{TOTAL}{REPEAT}(var r (Repeat :item 'a' :times 2))\n(total! r)"),
            Code::MissingTrait,
        ),
        // the impl's functions follow the instance: pull! gives Option<i64>
        (
            format!(
                "{ITER}(contract Words (struct [n:i64]) \"W.\")
(impl Source<i64> Words (def pull! (fn [w] (Some \"a\"))))"
            ),
            Code::TypeMismatch,
        ),
    ];
    for (source, code) in cases {
        let found = failure(&source);
        assert_eq!(
            found.kind,
            Kind::Error(code),
            "{source}\n{}",
            found.headline
        );
    }
}
