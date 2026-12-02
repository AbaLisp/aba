//! A struct taken apart by `match`, as Rust's `let Entry { key, value } = e`:
//! each field goes to the name written after it.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, printed_lines, run};

const ENTRY: &str =
    r#"(contract Entry (struct [key:str value:Vector<i64>]) "A key and its value.")"#;

fn rejected(source: &str, code: Code) {
    let diagnostic = failure(source);
    assert_eq!(
        diagnostic.kind,
        Kind::Error(code),
        "{source}\n{}",
        run(source).text
    );
}

fn printed(source: &str) -> Vec<String> {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    printed_lines(&result.events)
}

#[test]
fn a_struct_a_function_owns_is_taken_apart() {
    let lines = printed(&format!(
        r#"{ENTRY}
(contract value-out [own Entry] Vector<i64> "Takes the value out of an entry.")
(def value-out (fn [e] (match e (Entry :key _ :value v) v)))
(contract both [own Entry] Vector<str> "The key, and how many values.")
(def both (fn [e] (match e (Entry :key k :value v) [k (show (len v))])))
(contract key-out [own Entry] str "Takes the key, and leaves the rest.")
(def key-out (fn [e] (match e (Entry :key k) k)))
(println (show (value-out (Entry :key "a" :value [1 2]))))
(println (show (both (Entry :key "b" :value [3]))))
(println (key-out (Entry :key "c" :value [])))"#
    ));
    assert_eq!(lines, ["[1 2]", r#"["b" "1"]"#, "c"]);
}

#[test]
fn a_struct_that_is_only_read_lends_its_fields() {
    let lines = printed(&format!(
        r#"{ENTRY}
(contract size [Entry] usize "How long the key and the value are together.")
(def size (fn [e] (match e (Entry :key k :value v) (+ (len k) (len v)))))
(contract f [] nil "Reads a local through a pattern, and still has it.")
(def f (fn []
  (var e (Entry :key "ab" :value [1 2 3]))
  (println (show (size e)))
  (println (show (match e (Entry :value v) (len v))))
  (put! e :key "abc")
  (println (show e))
  nil))
(f)"#
    ));
    assert_eq!(lines, ["5", "3", r#"(Entry :key "abc" :value [1 2 3])"#]);
    // a field of a struct that is only lent cannot be taken
    rejected(
        &format!(
            "{ENTRY}\n(contract take [Entry] Vector<i64> \"Takes what it was lent.\")\n(def take (fn [e] (match e (Entry :value v) v)))"
        ),
        Code::UseAfterMove,
    );
    // and the struct cannot change while a field of it is lent
    rejected(
        &format!(
            r#"{ENTRY}
(contract f [] usize "Changes a struct while a field of it is lent.")
(def f (fn []
  (var e (Entry :key "ab" :value [1 2 3]))
  (match e (Entry :value v) (do (put! e :value []) (len v)))))"#
        ),
        Code::BorrowConflict,
    );
}

#[test]
fn a_struct_taken_apart_is_gone() {
    // the vector is asked for as its own, so the match takes the struct
    rejected(
        &format!(
            r#"{ENTRY}
(contract f [] nil "Uses a struct a match took apart.")
(def f (fn []
  (def e (Entry :key "ab" :value [1 2 3]))
  (def v:Vector<i64> (match e (Entry :value v) v))
  (println (show e))
  nil))"#
        ),
        Code::UseAfterMove,
    );
    // with no type asked for, the name is a borrow and the struct stays
    let lines = printed(&format!(
        r#"{ENTRY}
(contract f [] nil "Reads a field through a pattern, and still has the struct.")
(def f (fn []
  (def e (Entry :key "ab" :value [1 2 3]))
  (def v (match e (Entry :value v) v))
  (println (show [(len v) (len (get e :value))]))
  nil))
(f)"#
    ));
    assert_eq!(lines, ["[3 3]"]);
}

#[test]
fn a_generic_struct_is_taken_apart() {
    let lines = printed(
        r#"(contract Pair<A B> (struct [first:A second:B]) "Two things.")
(contract swap<A B> [own Pair<A B>] Pair<B A> "The two, the other way round.")
(def swap (fn [p] (match p (Pair :first a :second b) (Pair :first b :second a))))
(println (show (swap (Pair :first "x" :second [1]))))"#,
    );
    assert_eq!(lines, [r#"(Pair :first [1] :second "x")"#]);
}

#[test]
fn a_struct_pattern_names_the_struct_and_its_fields() {
    let cases = [
        // another struct
        (
            r#"(contract Other (struct [n:i64]) "Another."
)
(def e (Entry :key "a" :value []))
(match e (Other :n n) n)"#,
            Code::TypeMismatch,
        ),
        // a field it does not have
        (
            r#"(def e (Entry :key "a" :value []))
(match e (Entry :size s) s)"#,
            Code::UnknownField,
        ),
        // fields are named, as where a struct is built
        (
            r#"(def e (Entry :key "a" :value []))
(match e (Entry k v) k)"#,
            Code::BadForm,
        ),
        // it always matches, so nothing can come after it
        (
            r#"(def e (Entry :key "a" :value []))
(match e (Entry :key k) (len k) _ 0)"#,
            Code::BadForm,
        ),
        // and a value that is not a struct has no fields to name
        ("(match (Some 1) (Entry :key k) 0)", Code::TypeMismatch),
    ];
    for (case, code) in cases {
        rejected(&format!("{ENTRY}\n{case}"), code);
    }
}

// A struct that holds something with a drop!. Each part is dropped once,
// by the name it went to

const NOISY: &str = r#"(contract Noisy (struct [name:str]) "Says when it goes.")
(impl Drop Noisy (def drop! (fn [n] (do (print "drop ") (println (get n :name))))))
(contract Crate (struct [label:str inside:Noisy]) "A label, and a Noisy inside.")"#;

#[test]
fn a_struct_that_holds_a_value_with_a_drop_is_taken_apart() {
    let lines = printed(&format!(
        r#"{NOISY}
(contract open [own Crate] Noisy "Takes the Noisy out of its crate.")
(def open (fn [c] (match c (Crate :label _ :inside n) n)))
(contract peek [Crate] usize "Reads the crate where it is.")
(def peek (fn [c] (match c (Crate :label l :inside n) (+ (len l) (len (get n :name))))))
(contract f [] nil "Opens one crate and reads another.")
(def f (fn []
  (def n (open (Crate :label "c" :inside (Noisy :name "one"))))
  (println "opened")
  (def kept (Crate :label "k" :inside (Noisy :name "two")))
  (println (show (peek kept)))
  nil))
(f)
(println "end")"#
    ));
    assert_eq!(lines, ["opened", "4", "drop two", "drop one", "end"]);
    // a part that is dropped goes to a name, which then owns it
    rejected(
        &format!(
            "{NOISY}\n(contract label-of [own Crate] str \"Takes the label.\")\n(def label-of (fn [c] (match c (Crate :label l) l)))"
        ),
        Code::UseAfterMove,
    );
}

#[test]
fn a_struct_with_a_drop_of_its_own_is_read_not_taken_apart() {
    // its drop! runs on the whole value, so no part can leave it: rustc E0509
    rejected(
        &format!(
            "{NOISY}\n(contract name-out [own Noisy] str \"Takes the name.\")\n(def name-out (fn [n] (match n (Noisy :name s) s)))"
        ),
        Code::UseAfterMove,
    );
    let lines = printed(&format!(
        r#"{NOISY}
(contract name-size [Noisy] usize "How long the name is.")
(def name-size (fn [n] (match n (Noisy :name s) (len s))))
(contract f [] nil "Reads a Noisy through a pattern.")
(def f (fn [] (def n (Noisy :name "abc")) (println (show (name-size n))) nil))
(f)"#
    ));
    assert_eq!(lines, ["3", "drop abc"]);
}
