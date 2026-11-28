//! Type-checker holes from the November 16 audit: each program here was
//! accepted and then crashed Aba, put a value of one type where another
//! was expected, or left a value with two owners or none.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, printed_lines, run};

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

// A type parameter is filled in wherever it is written

#[test]
fn a_channel_or_a_dread_of_a_type_parameter_is_made_for_its_type() {
    let lines = printed(
        r#"(trait Count "Counts." (contract num [Self] i64 "A number for it."))
(impl Count i64 (defn num [n] (+ n 1)))
(contract mk<T:Count> [own T] Chan<T> "A channel with x waiting.")
(defn mk [x] (def c:Chan<T> (chan 1)) (send! c x) c)
(contract later<T> [own T] Dread<T> "A dread that gives x.")
(defn later [x] (dread (fn [] (clone x))))
(def c (mk 5))
(def n (num (take! c)))
(println (show (+ n 1)))
(contract Box<T> (struct [ch:Chan<T>]) "Holds a channel.")
(def b:Box<str> (Box :ch (chan 1)))
(send! (get b :ch) "text")
(println (take! (get b :ch)))
(println (show (resume (later 7))))"#,
    );
    assert_eq!(lines, ["7", "text", "(Some 7)"]);
}

// A type cannot be cleared while a trait or an impl still uses it

#[test]
fn a_type_a_trait_or_an_impl_uses_cannot_be_cleared() {
    let cases = [
        // a trait's contract takes one
        r#"(contract P (struct [x:i64]) "A P.")
(contract Q (struct [n:i64]) "A Q.")
(trait Foo "Uses a P." (contract foo [Self P] i64 "Reads x of the P."))
(impl Foo Q (defn foo [q p] (+ (get p :x) (get q :n))))
(clear P)"#,
        // an impl is for a type built from it
        r#"(contract P (struct [x:i64]) "A P.")
(trait Sum "Sums." (contract sum [Self] usize "Adds."))
(impl Sum Vector<P> (defn sum [v] (len v)))
(clear P)"#,
    ];
    for case in cases {
        rejected(case, Code::ClearWhileUsed);
    }
}

// A name the language uses for a type is not a struct's to take

#[test]
fn a_struct_cannot_be_called_ref() {
    rejected(
        r#"(contract Ref<T> (struct [v:T]) "Not a borrow.")"#,
        Code::AlreadyDefined,
    );
}

// One owner, and one drop, for each value

const RES: &str = r#"(contract Res (struct [id:i64]) "A resource.")
(impl Drop Res (defn drop! [r] (println "drop Res")))
(contract mk [i64] Res "Makes one.")
(defn mk [n] (Res :id n))"#;

#[test]
fn a_field_is_named_once() {
    let entry = r#"(contract Entry (struct [key:Vector<i64> n:i64]) "A key and a number.")"#;
    // in a pattern, where two names would own one value
    rejected(
        &format!(
            "{entry}\n(contract f [own Entry] i64 \"Takes one field twice.\")\n(defn f [e] (match e (Entry :key a :key b) (+ (len a) (len b))))"
        ),
        Code::BadForm,
    );
    // and where a struct is built, where the first value would be lost
    rejected(
        &format!("{entry}\n(def e (Entry :key [1] :key [2] :n 1))"),
        Code::BadForm,
    );
}

#[test]
fn send_gives_its_value_to_the_channel() {
    let cases = [
        "(var v [1 2 3]) (send! ch v) (len v)",
        "(var v [1 2 3]) (select (send! ch v) 0 _ 1) (len v)",
    ];
    for case in cases {
        rejected(
            &format!(
                "(contract f [] usize \"Uses a vector it sent.\")\n(defn f [] (def ch:Chan<Vector<i64>> (chan 1)) {case})"
            ),
            Code::UseAfterMove,
        );
    }
    // a field cannot be sent where it is: that would be a copy
    rejected(
        r#"(contract Bag (struct [items:Vector<i64>]) "Holds items.")
(contract f [Bag] nil "Sends a field of what it was lent.")
(defn f [b] (def ch:Chan<Vector<i64>> (chan 1)) (send! ch (get b :items)) nil)"#,
        Code::UseAfterMove,
    );
    let lines = printed(
        r#"(contract f [] usize "Sends a copy, and keeps the vector.")
(defn f [] (def ch:Chan<Vector<i64>> (chan 1)) (var v [1 2 3]) (send! ch (clone v)) (var w (take! ch)) (push! w 4) (+ (len v) (len w)))
(println (show (f)))"#,
    );
    assert_eq!(lines, ["7"]);
}

#[test]
fn a_borrow_cannot_point_into_a_parameter_the_function_took() {
    rejected(
        &format!(
            "{RES}\n(contract keep [own Res] Ref<Res> \"Gives a borrow of what it took.\")\n(defn keep [r] r)"
        ),
        // rustc's verdict, as on `fn keep(r: Res) -> &Res { &r }`
        Code::BorrowConflict,
    );
}

#[test]
fn a_value_made_and_not_kept_is_dropped() {
    // the last form of a loop's body
    let lines = printed(&format!(
        r#"{RES}
(contract go [] i64 "Makes a Res each round and keeps none.")
(defn go [] (var i 0) (while (< i 2) (set! i (+ i 1)) (mk i)) 0)
(println "start")
(go)
(println "end")"#
    ));
    assert_eq!(lines, ["start", "drop Res", "drop Res", "end"]);
    // one made for a generic function that only reads it is kept till
    // the form ends, as Rust keeps a temporary to the end of its
    // statement, and dropped once
    let lines = printed(&format!(
        "{RES}\n(contract peek<T> [T] i64 \"Reads it.\")\n(defn peek [x] 1)\n(contract go [] i64 \"Makes a Res only to read it.\")\n(defn go [] (def n (peek (mk 1))) (println \"read\") n)\n(go)\n(println \"end\")"
    ));
    assert_eq!(lines, ["drop Res", "read", "end"]);
    // and what a woven fn gives is dropped when it ends, as what a Rust
    // thread gives is
    let lines = printed(&format!("{RES}\n(weave (fn [] (mk 1)))\n(println \"end\")"));
    assert_eq!(lines, ["drop Res", "end"]);
}

#[test]
fn a_select_reads_or_gives_as_a_match_does() {
    // a result read from a name is that name's still, and not dropped here
    let lines = printed(&format!(
        r#"{RES}
(contract go [] i64 "A select that reads a Res, used as a statement.")
(defn go [] (def ch:Chan<i64> (chan 1)) (def r (mk 1)) (select [x (take! ch)] r _ r) (println "after select") 0)
(go)
(println "end")"#
    ));
    assert_eq!(lines, ["after select", "drop Res", "end"]);
}

#[test]
fn a_dread_cannot_be_cloned() {
    rejected(
        "(def d (dread (fn [] 1)))\n(def e (clone d))",
        Code::UseAfterMove,
    );
}

// A type written on a name is checked, or not allowed there

#[test]
fn a_type_written_on_a_name_is_never_ignored() {
    let cases = [
        // a fn's parameter, where a contract or a fn type already says
        (
            r#"(contract twice [i64] i64 "Twice n.")
(defn twice [n:str] (* n 2))"#,
            Code::TypeMismatch,
        ),
        (
            r#"(contract apply [(fn [i64] i64) i64] i64 "f of n.")
(defn apply [f n] (f n))
(apply (fn [x:str] x) 1)"#,
            Code::TypeMismatch,
        ),
        // a pattern's name takes its type from the value
        ("(match (Some 1) (Some x:str) x None 0)", Code::BadForm),
        (
            r#"(contract P (struct [a:i64]) "A P.")
(match (P :a 1) (P :a k:str) k)"#,
            Code::BadForm,
        ),
        // and set! takes a name that has its type already
        ("(var n 1)\n(set! n:str 2)", Code::BadForm),
    ];
    for (case, code) in cases {
        rejected(case, code);
    }
    // a written type that agrees is fine
    let lines = printed(
        r#"(contract twice [i64] i64 "Twice n.")
(defn twice [n:i64] (* n 2))
(println (show (twice 4)))"#,
    );
    assert_eq!(lines, ["8"]);
}

#[test]
fn a_pattern_inside_a_pattern_is_a_name() {
    let cases = [
        r#"(contract E (enum [A B]) "Two.")
(match (Some E/B) (Some E/A) 1 _ 0)"#,
        r#"(contract Expr (variant (Num i64) Zero) "A number.")
(match (Expr/Num 1) (Expr/Num 0) true _ false)"#,
    ];
    for case in cases {
        rejected(case, Code::BadForm);
    }
}

// The rules a name's ending sets hold for every name

#[test]
fn the_question_and_bang_rules_hold_without_a_contract() {
    let cases = [
        (
            r#"(contract f [] i64 "A local question that is a number.")
(defn f [] (def even? 4) even?)"#,
            Code::PredicateNotBool,
        ),
        ("(def top? 5)", Code::PredicateNotBool),
        (
            r#"(contract f [] nil "A local fn that changes its argument, with no bang.")
(defn f [] (def poke (fn [r:Ref<mut i64>] (set! r 9) nil)) nil)"#,
            Code::MutWithoutBang,
        ),
    ];
    for (case, code) in cases {
        rejected(case, code);
    }
}

// A name an impl's function calls is in use

#[test]
fn a_name_an_impl_calls_cannot_be_cleared() {
    rejected(
        r#"(contract helper [i64] i64 "Adds one.")
(defn helper [n] (+ n 1))
(contract Q (struct [n:i64]) "A Q.")
(trait Foo "Calls helper." (contract foo [Self] i64 "Calls helper."))
(impl Foo Q (defn foo [q] (helper (get q :n))))
(clear helper)"#,
        Code::ClearWhileUsed,
    );
}

// What is built in is not an impl's to replace

#[test]
fn an_impl_cannot_replace_what_is_built_in() {
    let cases = [
        "(impl Equal T [T] (defn == [a b] true))",
        "(impl Hash T [T] (defn hash [a] 7))",
        r#"(impl Show i64 (defn show [n] "an int"))"#,
    ];
    for case in cases {
        rejected(case, Code::AlreadyDefined);
    }
}

// In a function that gives a borrow, a parameter called get is a name

#[test]
fn a_parameter_called_get_is_not_the_built_in() {
    rejected(
        r#"(contract pick [Vector<i64> (fn [Vector<i64> i64] i64)] Ref<i64> "Calls its own get.")
(defn pick [v get] (get v 0))"#,
        // rustc's verdict: the borrow is of the call's result, which ends
        // with the function
        Code::BorrowConflict,
    );
}

#[test]
fn an_impl_of_drop_counts_wherever_it_is_written() {
    // as in Rust, where an impl is written does not matter: code written
    // before the impl of Drop drops a Res with it too
    let lines = crate::support::printed_lines(
        &crate::support::run(
            r#"(contract Res (struct [id:i64]) "A resource.")
(contract use-one [] i64 "Makes a Res, and lets it go at its end.")
(defn use-one [] (def r (Res :id 1)) (get r :id))
(impl Drop Res (defn drop! [r] (println "drop") nil))
(println (show (use-one)))"#,
        )
        .events,
    );
    assert_eq!(lines, ["drop", "1"]);
}

#[test]
fn an_argument_made_before_one_that_leaves_is_dropped() {
    // in a generic call, a generic struct and a variant case, as in a
    // plain call: each Res made is dropped once, when the later value
    // returns
    let result = crate::support::run(
        r#"(contract Res (struct [id:i64]) "A resource.")
(impl Drop Res (defn drop! [r] (println (show (get r :id))) nil))
(contract mk [i64] Res "Makes one.")
(defn mk [n] (Res :id n))
(contract keep2<T> [own T i64] i64 "Takes one.")
(defn keep2 [x n] n)
(contract Pair<T> (struct [a:T n:i64]) "A pair.")
(contract Shape (variant (Two Res i64) Empty) "A shape.")
(contract Wrap<T> (variant (Both T i64) Neither) "A generic variant.")
(contract generic-call [bool] i64 "A generic call whose second argument returns.")
(defn generic-call [c] (keep2 (mk 1) (if c (return 0) 1)))
(contract generic-struct [bool] i64 "A generic struct whose second field returns.")
(defn generic-struct [c] (def p (Pair :a (mk 2) :n (if c (return 0) 1))) 1)
(contract variant-case [bool] i64 "A variant case whose second value returns.")
(defn variant-case [c] (def s (Shape/Two (mk 3) (if c (return 0) 1))) 1)
(contract generic-case [bool] i64 "A generic variant case whose second value returns.")
(defn generic-case [c] (def s (Wrap/Both (mk 4) (if c (return 0) 1))) 1)
(generic-call true)
(generic-struct true)
(variant-case true)
(generic-case true)
(println "left early")
(generic-call false)
(generic-struct false)
(variant-case false)
(generic-case false)"#,
    );
    assert_eq!(
        result.outcome,
        aba_driver::session::Outcome::Ran,
        "{}",
        result.text
    );
    assert_eq!(
        crate::support::printed_lines(&result.events),
        ["1", "2", "3", "4", "left early", "1", "2", "3", "4"]
    );
}

#[test]
fn a_show_or_repr_written_later_is_used_by_code_checked_before_it() {
    // a function, a top-level value in a vector, and a struct that holds
    // one were all checked before the impls: each shows the user's way
    let result = crate::support::run_steps(&[
        r#"(contract Res (struct [id:i64]) "A resource.")
(contract Pair (struct [a:Res n:i64]) "Holds one.")
(contract Kind (variant (One Res) None) "A case that holds one.")
(contract text-of [Res] str "A Res as text.")
(defn text-of [r] (show r))
(contract pair-text [Pair] str "A Pair as text.")
(defn pair-text [p] (show p))
(def kept (Res :id 2))
(println (text-of kept))"#,
        r#"(impl Show Res (defn show [r] "a Res, shown"))"#,
        r#"(println (text-of kept))
(println (show kept))
(println (pair-text (Pair :a (Res :id 3) :n 1)))
(println (show [(Res :id 4)]))
(println (show (Kind/One (Res :id 5))))"#,
        r#"(impl Repr Res (defn repr [r] "<Res>"))"#,
        r#"(println (pair-text (Pair :a (Res :id 3) :n 1)))
(println (show [(Res :id 4)]))
(println (text-of kept))"#,
    ]);
    let printed: Vec<Vec<String>> = result
        .iter()
        .map(|step| crate::support::printed_lines(&step.events))
        .collect();
    for step in &result {
        assert_eq!(
            step.outcome,
            aba_driver::session::Outcome::Ran,
            "{}",
            step.text
        );
    }
    assert_eq!(printed[0], ["(Res :id 2)"]);
    assert_eq!(
        printed[2],
        [
            "a Res, shown",
            "a Res, shown",
            "(Pair :a (Res :id 3) :n 1)",
            "[(Res :id 4)]",
            "(Kind/One (Res :id 5))"
        ]
    );
    assert_eq!(
        printed[4],
        ["(Pair :a <Res> :n 1)", "[<Res>]", "a Res, shown"]
    );
}

#[test]
fn a_cleared_type_made_again_does_not_show_the_old_way() {
    let result = crate::support::run_steps(&[
        r#"(contract Res (struct [id:i64]) "A resource.")
(println (show (Res :id 1)))"#,
        r#"(impl Show Res (defn show [r] "the old way"))"#,
        r#"(println (show (Res :id 1)))"#,
        "(clear Res)",
        r#"(contract Res (struct [id:i64]) "A resource, made again.")
(println (show (Res :id 2)))"#,
    ]);
    for step in &result {
        assert_eq!(
            step.outcome,
            aba_driver::session::Outcome::Ran,
            "{}",
            step.text
        );
    }
    let printed: Vec<String> = result
        .iter()
        .flat_map(|step| crate::support::printed_lines(&step.events))
        .collect();
    assert_eq!(printed, ["(Res :id 1)", "the old way", "(Res :id 2)"]);
}

#[test]
fn a_generic_show_written_later_is_used_by_code_checked_before_it() {
    let result = crate::support::run_steps(&[
        r#"(contract Pair<T> (struct [a:T b:T]) "Two of a kind.")
(contract pair-text [Pair<i64>] str "A pair of numbers as text.")
(defn pair-text [p] (show p))
(println (pair-text (Pair :a 1 :b 2)))"#,
        r#"(impl Show Pair<T> [T] (defn show [p] "a pair, shown"))"#,
        r#"(println (pair-text (Pair :a 1 :b 2)))"#,
    ]);
    for step in &result {
        assert_eq!(
            step.outcome,
            aba_driver::session::Outcome::Ran,
            "{}",
            step.text
        );
    }
    let printed: Vec<String> = result
        .iter()
        .flat_map(|step| crate::support::printed_lines(&step.events))
        .collect();
    assert_eq!(printed, ["(Pair :a 1 :b 2)", "a pair, shown"]);
}

// Types may hold each other, as Rust's items may whatever their order: a
// type is named before its contract when that contract comes later in
// the same file.
#[test]
fn two_types_may_hold_each_other() {
    let lines = printed(
        r#"@(derive Equal)
(contract Stmt (variant (Print Expr) (Block Vector<Stmt>)) "A statement.")
@(derive Equal)
(contract Expr (variant (Num i64) (Do Vector<Stmt>)) "An expression.")
(def e (Expr/Do [(Stmt/Print (Expr/Num 1))]))
(println (show e))
(println (show (== e (clone e))))"#,
    );
    assert_eq!(lines, ["(Expr/Do [(Stmt/Print (Expr/Num 1))])", "true"]);
    // generic ones, each an instance of the other, open and closed
    let lines = printed(
        r#"(contract A<T> (struct [x:T b:Option<B<T>>]) "Holds a later generic type.")
(contract B<U> (struct [y:U a:Vector<A<U>> same:Vector<A<i64>>]) "Holds the first, two ways.")
(def a:A<str> (A :x "x" :b (Some (B :y "y" :a [(A :x "z" :b None)] :same [(A :x 1 :b None)]))))
(println (show a))"#,
    );
    assert_eq!(
        lines,
        [r#"(A :x "x" :b (Some (B :y "y" :a [(A :x "z" :b None)] :same [(A :x 1 :b None)])))"#]
    );
    // a function's contract names a type before its contract, too
    let lines = printed(
        r#"(contract use-it [Later] i64 "Names a type before its contract.")
(defn use-it [l] (get l :n))
(contract Later (struct [n:i64 kind:Kind]) "Defined after its first use.")
(contract Kind (enum [One Two]) "And this after that.")
(println (show (use-it (Later :n 4 :kind Kind/One))))"#,
    );
    assert_eq!(lines, ["4"]);
}

#[test]
fn a_type_no_contract_defines_is_still_unknown() {
    // no later contract is for `B`
    rejected(
        "(contract A (struct [b:B]) \"A.\")\n(contract C (struct [x:i64]) \"C.\")",
        Code::UnknownType,
    );
    // the later contract that is named has a type nothing defines
    rejected(
        "(contract Tree (variant Leaf (Fork Forest)) \"T.\")\n(contract Forest (struct [trees:Vector<Tree> name:Nope]) \"F.\")",
        Code::UnknownType,
    );
}

#[test]
fn a_generic_type_holds_itself_with_its_parameters() {
    let lines = printed(
        r#"(contract List<T> (variant Nil (Cons T List<T>)) "A linked list of any item.")
(contract length<T> [List<T>] i64 "How many items.")
(defn length [l] (match l List/Nil 0 (List/Cons _ rest) (+ 1 (length rest))))
(contract Pair<A B> (struct [a:A b:B next:Option<Pair<B A>>]) "Itself, with the types swapped.")
(def l:List<str> (List/Cons "a" (List/Cons "b" List/Nil)))
(def p:Pair<i64 str> (Pair :a 1 :b "b" :next (Some (Pair :a "c" :b 2 :next None))))
(println (show (length l)))
(println (show p))"#,
    );
    assert_eq!(
        lines,
        [
            "2",
            r#"(Pair :a 1 :b "b" :next (Some (Pair :a "c" :b 2 :next None)))"#
        ]
    );
    // one that grows each time it holds itself has no end
    rejected(
        "(contract Grow<T> (struct [x:T next:Option<Grow<Vector<T>>>]) \"G.\")\n(def g:Grow<i64> (Grow :x 1 :next None))",
        Code::UnknownType,
    );
}

// A read-only borrow of a `Copy` value is kept as the value, and still
// borrows what it was read out of
#[test]
fn a_borrow_of_a_copy_item_borrows_what_holds_the_item() {
    let lines = printed(
        r#"(contract first [Vector<i64>] Option<Ref<i64>> "Item 0, lent.")
(defn first [v] (get v 0))
(contract first-big [Vector<i64>] Option<Ref<i64>> "The first item over 1, lent.")
(defn first-big [v] (each [x v] (when (> x 1) (return (Some x)))) None)
(def v [1 2])
(println (show (first v)))
(println (show (first-big v)))"#,
    );
    assert_eq!(lines, ["(Some 1)", "(Some 2)"]);
    let cases = [
        // of an item of the function's own vector, by a match and by each
        r#"(contract f [] Option<Ref<i64>> "A borrow of its own vector's item.")
(defn f [] (def v [1 2]) (match (get v 0) (Some x) (Some x) None None))"#,
        r#"(contract f [] Option<Ref<i64>> "A borrow of its own vector's item.")
(defn f [] (def v [1 2]) (each [x v] (return (Some x))) None)"#,
        // the vector cannot change while the borrows of its items are used
        r#"(contract keep [Vector<i64>] Vector<Ref<i64>> "Borrows of the items over 1.")
(defn keep [v] (var out:Vector<Ref<i64>> []) (each [x v] (when (> x 1) (push! out x))) out)
(contract main [] nil "Runs.")
(defn main [] (var v [1 2 3]) (def k (keep v)) (push! v 4) (println (show k)))
(main)"#,
    ];
    for case in cases {
        rejected(case, Code::BorrowConflict);
    }
}

// A name typed by a later use has one type: the first use that says it
#[test]
fn a_name_typed_by_a_later_use_keeps_that_type() {
    // nothing after it says what it holds
    rejected(
        r#"(contract main [] nil "Runs.")
(defn main [] (var out []) (println "none"))"#,
        Code::UnknownItemType,
    );
    // the name is made again before anything says
    rejected(
        r#"(contract main [] nil "Runs.")
(defn main [] (var out []) (def out [1]) (println (show out)))"#,
        Code::UnknownItemType,
    );
    // the first use says char, so a str does not go in
    rejected(
        r#"(contract main [] nil "Runs.")
(defn main [] (var out []) (push! out 'c') (push! out "a") (println (show out)))"#,
        Code::TypeMismatch,
    );
    // and neither does it go where a vector of str is asked for
    rejected(
        r#"(contract words [Vector<str>] usize "How many.")
(defn words [v] (len v))
(contract main [] nil "Runs.")
(defn main [] (var out []) (push! out 'c') (println (show (words out))))"#,
        Code::WrongArgumentType,
    );
    // a number written with no type says the least, so the str after it
    // is what the vector holds, and the number does not go in
    rejected(
        r#"(contract main [] nil "Runs.")
(defn main [] (var out []) (push! out 1) (push! out "a") (println (show out)))"#,
        Code::TypeMismatch,
    );
}

// A variant's case holds a borrow as a struct's field does: one that
// may not change, under a source name the variant's contract has
#[test]
fn a_variant_names_the_source_of_each_borrow_it_holds() {
    rejected(
        r#"(contract Bad (variant (Word Ref<str>) End) "No source name.")"#,
        Code::BadForm,
    );
    rejected(
        r#"(contract Bad<^a> (variant (Word Ref<^b str>) End) "Another source name.")"#,
        Code::BadForm,
    );
    rejected(
        // a borrow to change it holds names its source too
        r#"(contract Bad<^a> (variant (Word Ref<mut str>) End) "Changeable.")"#,
        Code::BadForm,
    );
    let lines = printed(
        r#"(contract Tok<^s> (variant (Word Ref<^s str>) End) "A token.")
(contract text<^s> [Tok<^s>] Ref<^s str> "The word.")
(defn text [t] (match t (Tok/Word w) w Tok/End (panic "end")))
(contract main [] nil "Runs.")
(defn main []
  (def code "hi")
  (def toks [(Tok/Word code) Tok/End])
  (println (show toks))
  (println (text (Tok/Word code))))
(main)"#,
    );
    assert_eq!(lines, ["[(Tok/Word \"hi\") Tok/End]", "hi"]);
}

// A fn's type names what the fn borrows, as Rust's `dyn Fn() + 'a`:
// `(fn ^a [] i64)`. One that borrows nothing says `^static`
#[test]
fn a_fn_type_names_what_the_fn_borrows() {
    // an alias is written with the source names of its type
    rejected(
        r#"(contract Run (alias (fn ^a [] i64)) "No source name.")"#,
        Code::BadForm,
    );
    // and so is a struct that holds one
    rejected(
        r#"(contract Run<^a> (alias (fn ^a [] i64)) "A fn that borrows.")
(contract Job (struct [run:Run<^a>]) "No source name.")"#,
        Code::BadForm,
    );
    rejected(
        r#"(contract Run<^a> (alias (fn ^a [] i64)) "A fn that borrows.")
(contract Job<^a> (struct [run:Run<^a ^a>]) "One name too many.")"#,
        Code::UnknownType,
    );
    let lines = printed(
        r#"(contract Run<^a> (alias (fn ^a [] usize)) "A fn that borrows.")
(contract Job<^a> (struct [name:str run:Run<^a>]) "A job.")
(contract job<^x> [Ref<^x Vector<i64>>] Job<^x> "A job that reads it.")
(defn job [v] (Job :name "len" :run (fn [] (len v))))
(contract twice [own (fn [] usize)] usize "Calls a fn that may borrow, twice.")
(defn twice [f] (+ (f) (f)))
(contract kept [own (fn ^static [] i64)] (fn ^static [] i64) "Gives back a fn that borrows nothing.")
(defn kept [f] f)
(contract main [] nil "Runs.")
(defn main []
  (var v [1 2 3])
  # the job, and the fn it holds, end with the block: what a fn holds
  # borrows until it is dropped, as a Rust Box<dyn Fn()> does
  (do (def j (job v))
      (println (show ((get j :run)))))
  (println (show (twice (fn [] (len v)))))
  (push! v 4)
  (def k (kept (fn [] 5)))
  (println (show (k))))
(main)"#,
    );
    assert_eq!(lines, ["3", "6", "5"]);
}
