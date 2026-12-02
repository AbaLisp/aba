//! Correct programs the checkers refused, from the November 16 audit: each
//! is one Rust takes, with `&`, `.clone()` and `move` written where Rust
//! needs them. Each runs now.

use aba_driver::session::Outcome;

use crate::support::{printed_lines, run};

const FIRST_REF: &str = r#"(contract first-ref [Vector<i64>] Ref<i64> "Item 0, borrowed.")
(def first-ref (fn [v] (get v 0)))"#;

fn printed(source: &str) -> Vec<String> {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    printed_lines(&result.events)
}

// A borrow ends at its last use, wherever in a form that is

#[test]
fn a_borrow_read_in_a_test_is_done_by_the_branch() {
    let lines = printed(&format!(
        r#"{FIRST_REF}
(contract f [] usize "Reads through a borrow in a test, then adds an item.")
(def f (fn [] (var v [1 2 3]) (def r (first-ref v)) (if (< r 5) (push! v 4) nil) (len v)))
(contract replace-word! [mut Vector<str> str str] nil "Puts new where old is.")
(def replace-word! (fn [words old new]
  (for [i 0 (len words)]
    (match (get words i)
      (Some w) (when (== w old) (put! words i (clone new)))
      None nil))))
(contract g [] usize "Looks at the first item in a let, then adds one.")
(def g (fn []
  (var v ["a" "b"])
  (let [first (get v 0)]
    (println (show first))
    (push! v "c"))
  (len v)))
(println (show (f)))
(var words ["a" "b" "a"])
(replace-word! words "a" "z")
(println (show words))
(println (show (g)))"#
    ));
    assert_eq!(lines, ["4", r#"["z" "b" "z"]"#, r#"(Some "a")"#, "3"]);
}

#[test]
fn a_borrow_used_again_in_a_loop_still_holds() {
    // r is read again each round, so the vector cannot change in the loop
    let result = run(&format!(
        r#"{FIRST_REF}
(contract f [] i64 "Reads a borrow each round, and changes the vector.")
(def f (fn [] (var v [1 2 3]) (def r (first-ref v)) (var n 0) (while (< n 2) (if (< r 5) (push! v 4) nil) (set! n (+ n 1))) (len v)))"#
    ));
    assert_eq!(result.outcome, Outcome::Failed, "{}", result.text);
    // and one read after the branch holds through it
    let result = run(&format!(
        r#"{FIRST_REF}
(contract f [] i64 "Reads a borrow after the branch that changes the vector.")
(def f (fn [] (var v [1 2 3]) (def r (first-ref v)) (if (< r 5) (push! v 4) nil) (+ r 0)))"#
    ));
    assert_eq!(result.outcome, Outcome::Failed, "{}", result.text);
}

// A part of a value is changed where it is, as Rust's `s.items.push(x)`
// and `f(&mut rows[0])`

const STACK: &str = r#"(contract Stack (struct [items:Vector<str> depth:i64]) "Texts, and how deep it has been.")
@(derive Copy) (contract Point (struct [x:i64 y:i64]) "A point.")
(contract Line (struct [a:Point b:Point]) "Two points.")"#;

#[test]
fn a_field_is_changed_where_it_is() {
    let lines = printed(&format!(
        r#"{STACK}
(contract push-item! [mut Stack own str] nil "Add one.")
(def push-item! (fn [s item] (push! (get s :items) item)))
(contract pop-item! [mut Stack] Option<str> "Take the last one.")
(def pop-item! (fn [s] (pop! (get s :items))))
(var s (Stack :items [] :depth 0))
(push-item! s "a")
(push-item! s "b")
(push! (get s :items) "c")
(println (show (pop-item! s)))
(println (show s))
(var l (Line :a (Point :x 0 :y 0) :b (Point :x 1 :y 1)))
(put! (get l :a) :x 5)
(println (show l))"#
    ));
    assert_eq!(
        lines,
        [
            r#"(Some "c")"#,
            r#"(Stack :items ["a" "b"] :depth 0)"#,
            "(Line :a (Point :x 5 :y 0) :b (Point :x 1 :y 1))",
        ]
    );
}

#[test]
fn an_item_is_changed_where_it_is() {
    let lines = printed(
        r#"(contract f [] Vector<Vector<i64>> "Changes rows in place.")
(def f (fn []
  (var rows [[1] [2 3]])
  (push! (get rows 0) 9)
  (put! (get rows 1) 0 7)
  (swap! (get rows 1) 0 1)
  (def old (replace! (get rows 0) 0 5))
  (push! (get rows 1) old)
  rows))
(println (show (f)))"#,
    );
    assert_eq!(lines, ["[[5 9] [3 7 1]]"]);
}

#[test]
fn a_part_is_lent_to_a_function_to_change() {
    let lines = printed(&format!(
        r#"{STACK}
(contract grow! [mut Vector<str>] nil "Adds one text.")
(def grow! (fn [v] (push! v "new")))
(contract at! [mut Vector<Stack> usize] Ref<mut Stack> "Item i, to change.")
(def at! (fn [v i] (get v i)))
(contract deepen! [mut Stack i64] nil "Sets how deep.")
(def deepen! (fn [s n] (put! s :depth n)))
(contract f [] Vector<Stack> "Lends parts to functions.")
(def f (fn []
  (var all [(Stack :items [] :depth 0)])
  (grow! (get (get all 0) :items))
  (deepen! (at! all 0) 4)
  all))
(println (show (f)))"#
    ));
    assert_eq!(lines, [r#"[(Stack :items ["new"] :depth 4)]"#]);
}

#[test]
fn a_part_may_be_read_for_the_value_put_into_it() {
    // as Rust's `s.items.push(s.items.len())`
    let lines = printed(
        r#"(contract Counts (struct [seen:Vector<usize>]) "Numbers seen.")
(contract f [] Counts "Pushes the length onto the vector it is the length of.")
(def f (fn []
  (var c (Counts :seen [7]))
  (push! (get c :seen) (len (get c :seen)))
  (push! (get c :seen) (len (get c :seen)))
  c))
(println (show (f)))"#,
    );
    assert_eq!(lines, ["(Counts :seen [7 1 2])"]);
}

#[test]
fn a_part_changes_only_where_the_whole_may() {
    use aba_core::errors::diagnostic::Kind;
    let failed = |source: &str| {
        let result = run(source);
        assert_eq!(result.outcome, Outcome::Failed, "{source}\n{}", result.text);
        crate::support::failure(source).kind
    };
    // a def, and a parameter that is only lent to read
    let read_only = [
        format!("{STACK}\n(def s (Stack :items [] :depth 0))\n(push! (get s :items) \"a\")"),
        format!(
            "{STACK}\n(contract f [Stack] nil \"Changes what it was lent to read.\")\n(def f (fn [s] (push! (get s :items) \"a\")))"
        ),
    ];
    for source in read_only {
        assert!(matches!(failed(&source), Kind::Error(_)), "{source}");
    }
    // an item that is not there panics, as an index does in Rust
    assert_eq!(
        failed("(var rows [[1]])\n(push! (get rows 5) 9)"),
        Kind::Panic
    );
}

#[test]
fn a_part_being_changed_locks_the_whole() {
    use aba_core::errors::codes::Code;
    use aba_core::errors::diagnostic::Kind;
    let cases = [
        // the same part lent to change twice in one call
        r#"(contract both! [mut Vector<i64> mut Vector<i64>] nil "Changes two vectors.")
(def both! (fn [a b] (push! a 1) (push! b 2)))
(contract f [] nil "Lends one part twice.")
(def f (fn [] (var rows [[1] [2]]) (both! (get rows 0) (get rows 0)) nil))"#,
        // a borrow of the whole is still in use
        r#"(contract row! [mut Vector<Vector<i64>> usize] Ref<mut Vector<i64>> "Row i, to change.")
(def row! (fn [v i] (get v i)))
(contract f [] nil "Changes a part under a borrow.")
(def f (fn [] (var rows [[1] [2]]) (def r (row! rows 0)) (push! (get rows 1) 3) (push! r 9) nil))"#,
    ];
    for source in cases {
        let diagnostic = crate::support::failure(source);
        assert_eq!(
            diagnostic.kind,
            Kind::Error(Code::BorrowConflict),
            "{source}\n{}",
            run(source).text
        );
        // the checker's own name for the borrow is never shown
        assert!(!run(source).text.contains("` part"), "{}", run(source).text);
    }
}

#[test]
fn a_part_is_changed_in_a_loop_in_a_generic_and_through_a_borrow() {
    let lines = printed(
        r#"(contract Stack (struct [items:Vector<str> depth:i64]) "Texts, and how deep.")
(contract at! [mut Vector<Stack> usize] Ref<mut Stack> "Item i, to change.")
(def at! (fn [v i] (get v i)))
(contract add!<T> [mut Vector<Vector<T>> usize own T] nil "Adds to row i.")
(def add! (fn [v i x] (push! (get v i) x)))
(contract f [] Vector<Vector<usize>> "Fills rows in a loop.")
(def f (fn []
  (var rows:Vector<Vector<usize>> [[] [] []])
  (for [i 0 3] (push! (get rows i) i) (add! rows i (* i 2)))
  (push! (get rows (- (len rows) 1)) 9)
  rows))
(println (show (f)))
(contract g [] Vector<Stack> "Changes a part through a borrow.")
(def g (fn []
  (var all [(Stack :items [] :depth 0)])
  (def r (at! all 0))
  (push! (get r :items) "x")
  (put! r :depth 2)
  all))
(println (show (g)))"#,
    );
    assert_eq!(
        lines,
        [
            "[[0 0] [1 2] [2 4 9]]",
            r#"[(Stack :items ["x"] :depth 2)]"#
        ]
    );
}

// A value is lent where a borrow is asked for, as Rust's
// `let friends: &Vec<String> = &p.friends;` and `Token { text: &code }`.
// Aba has no `&`: the type asked for says it is a borrow

const NODE: &str = r#"(contract Node (struct [value:str next:Option<Node>]) "A cell of a list.")
(contract Person (struct [name:str friends:Vector<str>]) "A person.")
(contract Token<^src> (struct [text:Ref<^src str> line:i64]) "A word, pointing into its source.")"#;

#[test]
fn a_field_bound_to_a_name_that_is_a_borrow_is_lent() {
    let lines = printed(&format!(
        r#"{NODE}
(contract describe [Person] str "A line about a person.")
(def describe (fn [p]
  (def friends:Ref<Vector<str>> (get p :friends))
  (var out (clone (get p :name)))
  (push! out " knows ")
  (push! out (show (len friends)))
  (each [f friends] (push! out " ") (push! out f))
  out))
(println (describe (Person :name "Ada" :friends ["Bob" "Cy"])))
(contract first-value [Option<Node>] Option<Ref<str>> "The first cell's value, lent.")
(def first-value (fn [head]
  (match head
    (Some node) (Some (get node :value))
    None None)))
(println (show (first-value (Some (Node :value "a" :next None)))))"#
    ));
    assert_eq!(lines, ["Ada knows 2 Bob Cy", r#"(Some "a")"#]);
}

#[test]
fn a_lent_value_bound_to_a_name_that_is_a_borrow_is_lent() {
    // a cursor down a list, as Rust's `let mut at: &Option<Node> = head;`
    let lines = printed(&format!(
        r#"{NODE}
(contract count [Option<Node>] i64 "How many cells.")
(def count (fn [head]
  (var n 0)
  (var at:Ref<Option<Node>> head)
  (loop
    (match at
      (Some node) (do (set! n (+ n 1)) (set! at (get node :next)))
      None (break)))
  n))
(println (show (count (Some (Node :value "a" :next (Some (Node :value "b" :next None)))))))"#
    ));
    assert_eq!(lines, ["2"]);
}

#[test]
fn a_value_is_lent_where_a_borrow_is_asked_for() {
    let lines = printed(&format!(
        r#"{NODE}
(contract Lexer<^src> (struct [chars:Ref<^src Vector<char>> pos:usize]) "A reader and its place.")
(contract lexer [^src Vector<char>] Lexer<^src> "A lexer at the start.")
(def lexer (fn [chars] (Lexer :chars chars :pos 0)))
(contract main [] nil "Runs.")
(def main (fn []
  (def source ['h' 'i'])
  (def lx (lexer source))
  (println (show (get (get lx :chars) (get lx :pos))))
  (def code "a b")
  (def t (Token :text code :line 1))
  (println (get t :text))
  (def p (Person :name "Ada" :friends []))
  (def u (Token :text (get p :name) :line 2))
  (println (get u :text))
  (println code)))
(main)"#
    ));
    assert_eq!(lines, ["(Some 'h')", "a b", "Ada", "a b"]);
}

#[test]
fn what_is_lent_is_not_given_changed_or_outlived() {
    use aba_core::errors::codes::Code;
    use aba_core::errors::diagnostic::Kind;
    let cases = [
        // a borrow is not the value: an own parameter is not given one
        (
            r#"(contract eat [own Vector<str>] nil "Takes it.")
(def eat (fn [v] nil))
(contract f [Person] nil "Gives away what it was lent.")
(def f (fn [p] (def friends:Ref<Vector<str>> (get p :friends)) (eat friends)))"#,
            Code::UseAfterMove,
        ),
        // the owner cannot change while the borrow is used
        (
            r#"(contract f [] nil "Changes a person a name borrows from.")
(def f (fn []
  (var p (Person :name "Ada" :friends []))
  (def name:Ref<str> (get p :name))
  (put! p :name "Bea")
  (println name)))"#,
            Code::BorrowConflict,
        ),
        (
            r#"(contract f [] nil "Changes a text a token borrows.")
(def f (fn []
  (var code "a b")
  (def t (Token :text code :line 1))
  (push! code "c")
  (println (get t :text))))"#,
            Code::BorrowConflict,
        ),
        // a borrow does not outlive what it borrows
        (
            r#"(contract f [] Token "A token of a text that is gone.")
(def f (fn [] (def code "a b") (Token :text code :line 1)))"#,
            Code::BorrowConflict,
        ),
        // a value made in place has nothing to borrow from
    ];
    for (source, code) in cases {
        let source = format!("{NODE}\n{source}");
        let diagnostic = crate::support::failure(&source);
        assert_eq!(
            diagnostic.kind,
            Kind::Error(code),
            "{source}\n{}",
            run(&source).text
        );
    }
    // a value made where a struct a def makes borrows it lasts as long as
    // the name, as rustc extends `let t = Token { text: &make(), .. }`
    let lines = printed(&format!(
        r#"{NODE}
(contract make [] str "A new text.")
(def make (fn [] "new"))
(contract f [] nil "Borrows a value made for the struct.")
(def f (fn [] (def t (Token :text (make) :line 1)) (println (get t :text))))
(f)"#
    ));
    assert_eq!(lines, ["new"]);
}

// A value is lent to change where a `Ref<mut>` is asked for, as Rust's
// `let a = &mut accounts[i];`, and `each!` goes over a vector lending
// each item to change, as `for a in accounts.iter_mut()`

const ACCOUNT: &str =
    r#"(contract Account (struct [owner:str balance:i64]) "An owner and what they hold.")"#;

#[test]
fn a_place_is_lent_to_change_where_a_ref_mut_is_asked_for() {
    let lines = printed(&format!(
        r#"{ACCOUNT}
(contract f [] Vector<Account> "Changes an item and a count through borrows.")
(def f (fn []
  (var all [(Account :owner "a" :balance 100) (Account :owner "b" :balance 200)])
  (var count 0)
  (for [i 0 (len all)]
    (def a:Ref<mut Account> (get all i))
    (put! a :balance (+ (get a :balance) 1))
    (def n:Ref<mut i64> count)
    (set! n (+ n 1)))
  (def owner:Ref<mut str> (get (get all 0) :owner))
  (push! owner "!")
  (println (show count))
  all))
(println (show (f)))"#
    ));
    assert_eq!(
        lines,
        [
            "2",
            r#"[(Account :owner "a!" :balance 101) (Account :owner "b" :balance 201)]"#
        ]
    );
}

#[test]
fn each_bang_lends_each_item_to_change() {
    let lines = printed(&format!(
        r#"{ACCOUNT}
(contract add-interest! [mut Vector<Account>] nil "One percent more for each.")
(def add-interest! (fn [accounts]
  (each! [a accounts]
    (put! a :balance (+ (get a :balance) (/ (get a :balance) 100))))))
(var all [(Account :owner "a" :balance 100) (Account :owner "b" :balance 200)])
(add-interest! all)
(println (show all))
(var rows [[1] [2 3]])
(each! [row rows] (push! row 0))
(println (show rows))
(var nums [1 2 3])
(each! [n nums] (set! n (* n 10)))
(println (show nums))
(contract Grid (struct [rows:Vector<Vector<usize>> name:str]) "Rows, and a name.")
(var g (Grid :rows [[1] [2]] :name "g"))
(each! [row (get g :rows)] (push! row (len (get g :name))))
(println (show g))"#
    ));
    assert_eq!(
        lines,
        [
            r#"[(Account :owner "a" :balance 101) (Account :owner "b" :balance 202)]"#,
            "[[1 0] [2 3 0]]",
            "[10 20 30]",
            r#"(Grid :rows [[1 1] [2 1]] :name "g")"#
        ]
    );
}

#[test]
fn what_is_lent_to_change_is_locked() {
    use aba_core::errors::codes::Code;
    use aba_core::errors::diagnostic::Kind;
    let cases = [
        // the owner is not read while the borrow may change it
        (
            r#"(contract f [] nil "Reads a var a borrow may change.")
(def f (fn [] (var count 0) (def n:Ref<mut i64> count) (println (show count)) (set! n 1)))"#,
            Kind::Error(Code::BorrowConflict),
        ),
        // the vector does not change size under an item's borrow
        (
            r#"(contract f [] nil "Grows a vector while an item is lent.")
(def f (fn [] (var rows [[1]]) (each! [row rows] (push! rows [2]) (push! row 0))))"#,
            Kind::Error(Code::BorrowConflict),
        ),
        // only a place that may change is lent to change
        (
            r#"(contract f [] nil "Borrows a def to change.")
(def f (fn [] (def count 0) (def n:Ref<mut i64> count) (set! n 1)))"#,
            Kind::Error(Code::MutArgumentNotVar),
        ),
    ];
    for (source, kind) in cases {
        let diagnostic = crate::support::failure(source);
        assert_eq!(diagnostic.kind, kind, "{source}\n{}", run(source).text);
    }
}

// The names a pattern makes change the matched value where it is, when
// the value may change, as Rust's `match t { Tree::Node(l, v, r) => .. }`
// does with a `&mut` t

const TREE: &str = r#"(contract Tree (variant Leaf (Node Tree i64 Tree)) "A search tree.")
(contract Shape (variant (Circle f64) (Rect f64 f64)) "A shape.")
(contract insert! [mut Tree i64] nil "Add n in place.")
(def insert! (fn [t n]
  (match t
    Tree/Leaf (set! t (Tree/Node Tree/Leaf n Tree/Leaf))
    (Tree/Node l v r) (if (< n v) (insert! l n) (insert! r n)))))"#;

#[test]
fn a_pattern_name_changes_a_variant_where_it_is() {
    let lines = printed(&format!(
        r#"{TREE}
(var t Tree/Leaf)
(insert! t 5)
(insert! t 2)
(insert! t 8)
(insert! t 1)
(println (show t))
(contract scale! [mut Shape f64] nil "Grow a shape by k.")
(def scale! (fn [s k]
  (match s
    (Shape/Circle r) (do (set! r (* r k)) (println (show r)))
    (Shape/Rect w h) (do (set! w (* w k)) (set! h (* h k))))))
(var c (Shape/Circle 1.5))
(scale! c 2.0)
(var q (Shape/Rect 1.0 2.0))
(scale! q 3.0)
(println (show c))
(println (show q))"#
    ));
    assert_eq!(
        lines,
        [
            "(Tree/Node (Tree/Node (Tree/Node Tree/Leaf 1 Tree/Leaf) 2 Tree/Leaf) 5 (Tree/Node Tree/Leaf 8 Tree/Leaf))",
            "3.0",
            "(Shape/Circle 3.0)",
            "(Shape/Rect 3.0 6.0)"
        ]
    );
}

#[test]
fn a_pattern_name_changes_what_an_option_or_a_result_holds() {
    let lines = printed(
        r#"(contract add-line! [mut Option<Vector<str>> str] nil "Adds a line when there are lines.")
(def add-line! (fn [lines line]
  (match lines
    (Some ls) (push! ls (clone line))
    None nil)))
(var some:Option<Vector<str>> (Some ["a"]))
(add-line! some "b")
(println (show some))
(contract f [] nil "Changes what a var holds, in each kind of value.")
(def f (fn []
  (var count:Option<i64> (Some 1))
  (match count (Some n) (set! n (+ n 41)) None nil)
  (println (show count))
  (var done:Result<Vector<i64> str> (Ok [1]))
  (match done (Ok items) (push! items 2) (Err why) (push! why "!"))
  (println (show done))
  (var failed:Result<Vector<i64> str> (Err "no"))
  (match failed (Ok items) (push! items 2) (Err why) (push! why "!"))
  (println (show failed))))
(f)"#,
    );
    assert_eq!(
        lines,
        [
            r#"(Some ["a" "b"])"#,
            "(Some 42)",
            "(Ok [1 2])",
            r#"(Err "no!")"#
        ]
    );
}

#[test]
fn a_matched_value_is_locked_while_a_pattern_name_may_change_it() {
    use aba_core::errors::diagnostic::Kind;
    let cases = [
        // the whole value is read while a part is lent to change
        format!(
            r#"{TREE}
(contract f! [mut Tree] nil "Reads the tree while a side is lent to change.")
(def f! (fn [t]
  (match t
    Tree/Leaf nil
    (Tree/Node l v r) (do (insert! l 1) (println (show t)) (insert! r 2)))))"#
        ),
        // a value that cannot change lends no part to change
        format!(
            r#"{TREE}
(contract f [Tree] nil "Changes a tree it was only lent to read.")
(def f (fn [t]
  (match t
    Tree/Leaf nil
    (Tree/Node l v r) (insert! l 1))))"#
        ),
        r#"(contract f [] nil "Changes what a def holds.")
(def f (fn [] (def count:Option<i64> (Some 1)) (match count (Some n) (set! n 2) None nil)))"#
            .to_string(),
    ];
    for source in cases {
        let diagnostic = crate::support::failure(&source);
        assert!(
            matches!(diagnostic.kind, Kind::Error(_)),
            "{source}\n{}",
            run(&source).text
        );
    }
}

#[test]
fn a_pattern_name_changes_a_tagged_value_however_it_is_kept() {
    // in a struct's field, as an item of a vector, and with a drop of
    // its own, which runs once, when the value's owner ends
    let lines = printed(
        r#"(contract Shape (variant (Circle f64) (Rect f64 f64)) "A shape.")
(contract Who (variant (Named str i64) Anon) "A name and a count, or nobody.")
(contract Holder (struct [shape:Shape who:Who]) "Holds tagged values in place.")
(contract Noisy (struct [name:str]) "Says when dropped.")
(impl Drop Noisy (def drop! (fn [n] (println (get n :name)) nil)))
(contract f [] nil "Changes tagged values where they are.")
(def f (fn []
  (var h (Holder :shape (Shape/Rect 1.0 2.0) :who (Who/Named "ann" 1)))
  (def s:Ref<mut Shape> (get h :shape))
  (match s (Shape/Circle r) (set! r 0.0) (Shape/Rect w t) (do (set! t 9.0) (set! w (+ w t))))
  (def p:Ref<mut Who> (get h :who))
  (match p (Who/Named name n) (do (push! name "!") (set! n (+ n 1))) Who/Anon nil)
  (println (show h))
  (var shapes [(Shape/Circle 1.0) (Shape/Rect 2.0 3.0)])
  (each! [each shapes] (match each (Shape/Circle r) (set! r (* r 10.0)) (Shape/Rect w t) (set! t 0.5)))
  (println (show shapes))
  (var maybe:Vector<Option<i64>> [(Some 1) None (Some 3)])
  (each! [m maybe] (match m (Some n) (set! n (* n 2)) None nil))
  (println (show maybe))
  (var o (Some (Noisy :name "old")))
  (match o (Some n) (do (put! n :name "new") (set! o None)) None nil)
  (println "end")))
(f)"#,
    );
    assert_eq!(
        lines,
        [
            r#"(Holder :shape (Shape/Rect 10.0 9.0) :who (Who/Named "ann!" 2))"#,
            "[(Shape/Circle 10.0) (Shape/Rect 2.0 0.5)]",
            "[(Some 2) None (Some 6)]",
            "new",
            "end"
        ]
    );
}

// Two names spelled the same are two names: a use of the second is not a
// use of the first

#[test]
fn a_second_name_spelled_the_same_does_not_keep_a_borrow_alive() {
    let lines = printed(
        r#"(contract row! [mut Vector<Vector<i64>> usize] Ref<mut Vector<i64>> "Row i, to change.")
(def row! (fn [v i] (get v i)))
(contract f [] usize "Uses the name item for two different things.")
(def f (fn []
  (var v ["a" "b"])
  (def item (get v 0))
  (println (show item))
  (push! v "c")
  (def item (len v))
  item))
(println (show (f)))
(contract g [] Vector<Vector<i64>> "Uses the name r in a block of its own, then again.")
(def g (fn []
  (var rows [[1] [2]])
  (def r (row! rows 0))
  (push! r 9)
  (do (def r 5) (println (show r)))
  (push! (get rows 1) 7)
  (for [r 0 2] (println (show r)))
  rows))
(println (show (g)))"#,
    );
    assert_eq!(
        lines,
        [r#"(Some "a")"#, "3", "5", "0", "1", "[[1 9] [2 7]]"]
    );
}

#[test]
fn a_name_from_outside_a_block_is_still_used_after_a_block_shadows_it() {
    use aba_core::errors::codes::Code;
    use aba_core::errors::diagnostic::Kind;
    let source = r#"(contract row! [mut Vector<Vector<i64>> usize] Ref<mut Vector<i64>> "Row i, to change.")
(def row! (fn [v i] (get v i)))
(contract f [] nil "The first r is used after a block with an r of its own.")
(def f (fn []
  (var rows [[1] [2]])
  (def r (row! rows 0))
  (do (def r 5) (println (show r)) (push! (get rows 1) 7))
  (push! r 9)))"#;
    let diagnostic = crate::support::failure(source);
    assert_eq!(
        diagnostic.kind,
        Kind::Error(Code::BorrowConflict),
        "{}",
        run(source).text
    );
}

// A var given away in a loop and set again before the round ends has a
// value each round, as in Rust

#[test]
fn a_var_moved_in_a_loop_and_set_again_is_fine() {
    let lines = printed(
        r#"(contract chunks [Vector<i64> usize] Vector<Vector<i64>> "Runs of n items.")
(def chunks (fn [items n]
  (var out:Vector<Vector<i64>> [])
  (var chunk:Vector<i64> [])
  (each [x items]
    (push! chunk x)
    (when (== (len chunk) n)
      (push! out chunk)
      (set! chunk [])))
  (when (> (len chunk) 0) (push! out chunk))
  out))
(println (show (chunks [1 2 3 4 5] 2)))
(contract List (variant Nil (Cons str List)) "A linked list of texts.")
(contract reversed [own List] List "Last first.")
(def reversed (fn [l]
  (var out List/Nil)
  (var rest l)
  (loop
    (match rest
      List/Nil (break)
      (List/Cons x tail) (do (set! out (List/Cons x out)) (set! rest tail))))
  out))
(println (show (reversed (List/Cons "a" (List/Cons "b" List/Nil)))))"#,
    );
    assert_eq!(
        lines,
        [
            "[[1 2] [3 4] [5]]",
            r#"(List/Cons "b" (List/Cons "a" List/Nil))"#
        ]
    );
}

#[test]
fn a_var_given_away_as_a_loop_is_left_drops_once() {
    let lines = printed(
        r#"(contract Noisy (struct [name:str]) "Says when dropped.")
(impl Drop Noisy (def drop! (fn [n] (println (get n :name)) nil)))
(contract eat [own Noisy] nil "Takes it; it drops here.")
(def eat (fn [n] (println "eaten") nil))
(contract f [i64] nil "Gives n away and leaves the loop, in round stop.")
(def f (fn [stop]
  (var n (Noisy :name "a"))
  (for [i 0 3] (when (== i stop) (eat n) (break)))
  (println "end")))
(f 1)
(f 9)
(contract g [] nil "Gives n away and makes it again, each round.")
(def g (fn []
  (var n (Noisy :name "r0"))
  (for [i 0 2] (eat n) (set! n (Noisy :name (if (== i 0) "r1" "r2"))))
  (println "end")))
(g)"#,
    );
    assert_eq!(
        lines,
        [
            "eaten", "a", "end", "end", "a", "eaten", "r0", "eaten", "r1", "end", "r2"
        ]
    );
}

#[test]
fn a_var_a_round_leaves_moved_is_refused() {
    use aba_core::errors::codes::Code;
    use aba_core::errors::diagnostic::Kind;
    let eat = r#"(contract eat [own Vector<i64>] nil "Takes it.")
(def eat (fn [v] nil))"#;
    let cases = [
        // never set again
        "(def f (fn [] (var v [1]) (for [i 0 2] (eat v)) nil))",
        // set again on one path only
        "(def f (fn [] (var v [1]) (for [i 0 2] (eat v) (when (== i 0) (set! v []))) nil))",
        // the round is cut short before the set!
        "(def f (fn [] (var v [1]) (for [i 0 2] (eat v) (when (== i 0) (continue)) (set! v [])) nil))",
        // read after the loop, when the round that left had given it away
        "(def f (fn [] (var v [1]) (for [i 0 2] (eat v) (when (== i 0) (break)) (set! v [])) (eat v) nil))",
    ];
    for case in cases {
        let source = format!("{eat}\n(contract f [] nil \"Gives v away in a loop.\")\n{case}");
        let diagnostic = crate::support::failure(&source);
        assert_eq!(
            diagnostic.kind,
            Kind::Error(Code::UseAfterMove),
            "{source}\n{}",
            run(&source).text
        );
    }
}

// A function that gives a `Ref` may work out which borrow to give: with
// an `if`, a `match`, a call or a `return`, as Rust's
// `fn longer<'a>(a: &'a str, b: &'a str) -> &'a str` may

const ANIMAL: &str = r#"(contract Animal (variant (Dog str) (Cat str i64)) "A pet.")
(contract Team (struct [name:str members:Vector<str>]) "A team.")
(contract first-of [Vector<str>] Ref<str> "Item 0, lent.")
(def first-of (fn [v] (get v 0)))"#;

#[test]
fn a_ref_result_is_worked_out_by_an_if_a_match_a_call_or_a_return() {
    let lines = printed(&format!(
        r#"{ANIMAL}
(contract longer [str str] Ref<str> "The longer of two texts, lent.")
(def longer (fn [a b] (if (> (len a) (len b)) a b)))
(println (longer "hello" "hi"))
(contract leader [Team] Ref<str> "The first member, lent.")
(def leader (fn [t] (first-of (get t :members))))
(def t (Team :name "a" :members ["ada" "bob"]))
(println (leader t))
(contract name-of [Animal] Ref<str> "Its name, lent.")
(def name-of (fn [a]
  (match a
    (Animal/Dog n) n
    (Animal/Cat n _) n)))
(def pet (Animal/Cat "Tom" 9))
(println (name-of pet))
(contract name-or [Animal str] Ref<str> "Its name, or the other text for a dog.")
(def name-or (fn [a other]
  (match a
    (Animal/Dog n) (return other)
    (Animal/Cat n _) nil)
  (name-of a)))
(println (name-or pet "none"))
(println (name-or (Animal/Dog "Rex") "none"))"#
    ));
    assert_eq!(lines, ["hello", "ada", "Tom", "Tom", "none"]);
}

#[test]
fn a_ref_result_still_points_into_a_parameter_the_caller_keeps() {
    use aba_core::errors::diagnostic::Kind;
    let cases = [
        // a name of the function's own, which ends with it
        r#"(contract f [bool str] Ref<str> "One branch gives a text of its own.")
(def f (fn [c a] (def mine "mine") (if c a mine)))"#,
        // a parameter the function took for its own
        r#"(contract f [bool str own str] Ref<str> "One branch gives what it took.")
(def f (fn [c a b] (if c a b)))"#,
        // a value made in place
        r#"(contract make [] str "A new text.")
(def make (fn [] "new"))
(contract f [bool str] Ref<str> "One branch gives a value nothing holds.")
(def f (fn [c a] (if c a (make))))"#,
        // a parameter the contract does not name as the source
        r#"(contract f [bool ^a str str] Ref<^a str> "One branch gives the wrong parameter.")
(def f (fn [c a b] (if c a b)))"#,
        // a call that borrows from a name of the function's own
        r#"(contract f [] Ref<str> "Borrows from a vector of its own.")
(def f (fn [] (def v ["a"]) (first-of v)))"#,
    ];
    for case in cases {
        let source = format!("{ANIMAL}\n{case}");
        let diagnostic = crate::support::failure(&source);
        assert!(
            matches!(diagnostic.kind, Kind::Error(_)),
            "{source}\n{}",
            run(&source).text
        );
    }
    // the caller's borrow of the result locks what it points into
    let source = format!(
        r#"{ANIMAL}
(contract longer [str str] Ref<str> "The longer of two texts, lent.")
(def longer (fn [a b] (if (> (len a) (len b)) a b)))
(contract g [] nil "Changes a text the result may point into.")
(def g (fn [] (var a "hello") (var b "hi") (def r (longer a b)) (push! b "!") (println r)))"#
    );
    let diagnostic = crate::support::failure(&source);
    assert!(
        matches!(diagnostic.kind, Kind::Error(_)),
        "{}",
        run(&source).text
    );
}

// An arm that takes a part takes the value; an arm that takes none leaves
// it whole, as in Rust

#[test]
fn an_arm_that_takes_no_part_still_has_the_whole_value() {
    let lines = printed(
        r#"(contract Expr (variant (Num i64) (Neg Expr) (Add Expr Expr)) "An expression.")
(contract un-neg [own Expr] Expr "Takes off one Neg, or adds one.")
(def un-neg (fn [e]
  (match e
    (Expr/Neg x) x
    _ (Expr/Neg e))))
(println (show (un-neg (Expr/Neg (Expr/Num 1)))))
(println (show (un-neg (Expr/Num 2))))
(contract Noisy (struct [name:str]) "Says when dropped.")
(impl Drop Noisy (def drop! (fn [n] (println (get n :name)) nil)))
(contract Slot (variant (Full Noisy) Empty) "A noisy value, or nothing.")
(contract eat [own Noisy] nil "Takes it; it drops here.")
(def eat (fn [n] nil))
(contract keep-or-eat [own Slot bool] Slot "Gives the slot back whole, or eats what it holds.")
(def keep-or-eat (fn [s whole]
  (if whole
    (match s Slot/Empty s _ s)
    (match s (Slot/Full n) (do (eat n) Slot/Empty) Slot/Empty s))))
(do
  (def kept (keep-or-eat (Slot/Full (Noisy :name "kept")) true))
  (println "between")
  (def gone (keep-or-eat (Slot/Full (Noisy :name "eaten")) false))
  (println "end"))"#,
    );
    assert_eq!(
        lines,
        [
            "(Expr/Num 1)",
            "(Expr/Neg (Expr/Num 2))",
            "between",
            "eaten",
            "end",
            "kept"
        ]
    );
}

#[test]
fn an_arm_that_takes_a_part_has_given_the_whole_away() {
    use aba_core::errors::codes::Code;
    use aba_core::errors::diagnostic::Kind;
    let source = r#"(contract Expr (variant (Num i64) (Neg Expr) (Add Expr Expr)) "An expression.")
(contract eat [own Expr] nil "Takes it.")
(def eat (fn [e] nil))
(contract f [own Expr] Expr "Uses the whole value in the arm that took a part of it.")
(def f (fn [e]
  (match e
    (Expr/Neg x) (do (eat x) e)
    _ e)))"#;
    let diagnostic = crate::support::failure(source);
    assert_eq!(
        diagnostic.kind,
        Kind::Error(Code::UseAfterMove),
        "{}",
        run(source).text
    );
}

// A fn that changes a var from around it borrows the var to change, as a
// Rust closure that captures by `&mut` does. While the fn is in use the
// var is locked, and the fn cannot outlive it

// A fn that changes what it captured is a `(fn mut ..)`, lent to change,
// as Rust's `f: &mut impl FnMut(T)` is.
const FOR_EACH: &str = r#"(contract for-each!<T> [Vector<T> mut (fn mut [T] nil)] nil "Calls f with each item.")
(def for-each! (fn [items f] (each [x items] (f x))))"#;

#[test]
fn a_fn_changes_a_var_it_captured() {
    let lines = printed(&format!(
        r#"{FOR_EACH}
(contract main [] nil "Runs.")
(def main (fn []
  (var total 0)
  (var add (fn [w:str] (set! total (+ total (len w))) nil))
  (for-each! ["a" "bb"] add)
  (println (show total))
  (var seen:Vector<str> [])
  (def note (fn [w:str] (push! seen (clone w)) nil))
  (note "x")
  (note "y")
  (println (show seen))
  (var count 0)
  (def bump (fn [] (def twice (fn [] (set! count (+ count 2)) nil)) (twice) nil))
  (bump)
  (bump)
  (println (show count))))
(main)"#
    ));
    assert_eq!(lines, ["3", r#"["x" "y"]"#, "4"]);
}

#[test]
fn a_var_a_fn_may_change_is_locked_and_outlives_the_fn() {
    use aba_core::errors::diagnostic::Kind;
    let cases = [
        // read while the fn that may change it is still used
        r#"(contract f [] nil "Reads a var between two calls of a fn that changes it.")
(def f (fn [] (var total 0) (def k (fn [] (set! total 1) nil)) (k) (println (show total)) (k)))"#,
        // the fn given back, past the var's end
        r#"(contract f [] (fn [] nil) "Gives back a fn that changes a var of its own.")
(def f (fn [] (var total 0) (fn [] (set! total 1) nil)))"#,
        // kept in a vector that is given back
        r#"(contract f [] Vector<(fn [] nil)> "Gives back a vector of such a fn.")
(def f (fn [] (var total 0) [(fn [] (set! total 1) nil)]))"#,
        // a name that cannot change is not changed by a fn either
        r#"(contract f [] nil "A fn changes a def.")
(def f (fn [] (def total 0) (def k (fn [] (set! total 1) nil)) (k)))"#,
        // two fns that may change one var, both still used
        r#"(contract f [] nil "Two fns change one var.")
(def f (fn [] (var v [1]) (def a (fn [] (push! v 2) nil)) (def b (fn [] (push! v 3) nil)) (a) (b)))"#,
        // run by a dread, which may outlive the var
        r#"(contract f [] Dread<nil> "Gives back a dread whose fn changes a var of its own.")
(def f (fn [] (var total 0) (dread (fn [] (set! total 1) nil))))"#,
    ];
    for case in cases {
        let diagnostic = crate::support::failure(case);
        assert!(
            matches!(diagnostic.kind, Kind::Error(_)),
            "{case}\n{}",
            run(case).text
        );
    }
}

// A borrow of one field of a struct leaves its other fields free, as in
// Rust: `let n = &s.names; s.chars += 1;` and
// `let a = &mut s.a; let b = &mut s.b;`

const STATS: &str = r#"(contract Stats (struct [names:Vector<str> chars:usize seen:Vector<usize>]) "Names, how many chars, and what was seen.")
(contract Inner (struct [x:Vector<usize> y:Vector<usize>]) "Two vectors.")
(contract Outer (struct [inner:Inner tag:str]) "A struct in a struct.")
(contract both! [mut Vector<usize> mut Vector<usize>] nil "Changes two vectors.")
(def both! (fn [a b] (push! a 1) (push! b 2)))"#;

#[test]
fn a_borrow_of_one_field_leaves_the_others_free() {
    let lines = printed(&format!(
        r#"{STATS}
(contract measure! [mut Stats] nil "Count the chars of every name.")
(def measure! (fn [s]
  (each [n (get s :names)]
    (put! s :chars (+ (get s :chars) (len n)))
    (push! (get s :seen) (len n)))))
(var s (Stats :names ["a" "bcd"] :chars 0 :seen []))
(measure! s)
(println (show s))
(contract f [] Outer "Borrows parts apart from each other.")
(def f (fn []
  (var o (Outer :inner (Inner :x [] :y []) :tag "t"))
  (def x:Ref<mut Vector<usize>> (get (get o :inner) :x))
  (def y:Ref<mut Vector<usize>> (get (get o :inner) :y))
  (def tag:Ref<str> (get o :tag))
  (push! x 1)
  (push! y 2)
  (push! x (len tag))
  (both! (get (get o :inner) :x) (get (get o :inner) :y))
  o))
(println (show (f)))"#
    ));
    assert_eq!(
        lines,
        [
            r#"(Stats :names ["a" "bcd"] :chars 4 :seen [1 3])"#,
            r#"(Outer :inner (Inner :x [1 1 1] :y [2 2]) :tag "t")"#
        ]
    );
}

#[test]
fn a_borrow_of_a_field_still_locks_that_field_and_the_whole() {
    use aba_core::errors::codes::Code;
    use aba_core::errors::diagnostic::Kind;
    let cases = [
        // the same field, changed under a borrow of it
        "(def f (fn [] (var o (Outer :inner (Inner :x [] :y []) :tag \"t\")) (def tag:Ref<str> (get o :tag)) (put! o :tag \"new\") (println tag)))",
        // the same field, borrowed to change twice
        "(def f (fn [] (var o (Outer :inner (Inner :x [] :y []) :tag \"t\")) (both! (get (get o :inner) :x) (get (get o :inner) :x))))",
        // a field, and the struct that holds it
        "(def f (fn [] (var o (Outer :inner (Inner :x [] :y []) :tag \"t\")) (def x:Ref<mut Vector<usize>> (get (get o :inner) :x)) (put! o :inner (Inner :x [] :y [])) (push! x 1)))",
        // the whole value read while a field may change
        "(def f (fn [] (var o (Outer :inner (Inner :x [] :y []) :tag \"t\")) (def x:Ref<mut Vector<usize>> (get (get o :inner) :x)) (println (show o)) (push! x 1)))",
        // the whole value set while a field is borrowed
        "(def f (fn [] (var o (Outer :inner (Inner :x [] :y []) :tag \"t\")) (def tag:Ref<str> (get o :tag)) (set! o (Outer :inner (Inner :x [] :y []) :tag \"u\")) (println tag)))",
        // items of a field gone over while that field grows
        "(def f (fn [] (var s (Stats :names [\"a\"] :chars 0 :seen [])) (each [n (get s :names)] (push! (get s :names) (clone n)))))",
    ];
    for case in cases {
        let source =
            format!("{STATS}\n(contract f [] nil \"Breaks a borrow of a field.\")\n{case}");
        let diagnostic = crate::support::failure(&source);
        assert_eq!(
            diagnostic.kind,
            Kind::Error(Code::BorrowConflict),
            "{source}\n{}",
            run(&source).text
        );
    }
}

// An Option may hold a borrow that can change what it points at, as
// Rust's `Option<&mut T>`: find a thing, then change it

const FIND: &str = r#"(contract Item (struct [name:str qty:i64]) "A thing in stock.")
(contract find!<^a> [^a mut Vector<Item> str] Option<Ref<^a mut Item>> "The item with a name, to change.")
(def find! (fn [items name]
  # the index is found first: Rust's borrow checker does not let a
  # borrow to change leave a loop by one path while the loop goes on
  (var at (len items))
  (for [i 0 (len items)]
    (when (== (get (get items i) :name) name) (set! at i)))
  (when (< at (len items)) (return (Some (get items at))))
  None))"#;

#[test]
fn an_option_holds_a_borrow_that_may_change() {
    let lines = printed(&format!(
        r#"{FIND}
(contract first! [mut Vector<Item>] Option<Ref<mut Item>> "The first item, to change.")
(def first! (fn [items] (if (> (len items) 0) (Some (get items 0)) None)))
(contract main [] nil "Finds things and changes them.")
(def main (fn []
  (var items [(Item :name "a" :qty 1) (Item :name "b" :qty 2)])
  (match (find! items "b") (Some it) (put! it :qty 5) None nil)
  (def found (find! items "a"))
  (match found (Some it) (put! it :qty (+ (get it :qty) 8)) None nil)
  (match (first! items) (Some it) (push! (get it :name) "!") None nil)
  (println (show (match (find! items "zzz") (Some it) 1 None 0)))
  (println (show items))))
(main)"#
    ));
    assert_eq!(
        lines,
        ["0", r#"[(Item :name "a!" :qty 9) (Item :name "b" :qty 5)]"#]
    );
}

#[test]
fn an_option_of_a_borrow_that_may_change_locks_what_it_points_into() {
    use aba_core::errors::diagnostic::Kind;
    let cases = [
        // the vector read while the found item may still change
        r#"(contract f [] nil "Reads the vector under the borrow.")
(def f (fn [] (var items [(Item :name "a" :qty 1)]) (def found (find! items "a")) (println (show (len items))) (match found (Some it) (put! it :qty 2) None nil)))"#,
        // two found items alive at once
        r#"(contract f [] nil "Finds twice.")
(def f (fn [] (var items [(Item :name "a" :qty 1)]) (def a (find! items "a")) (def b (find! items "a")) (match a (Some it) (put! it :qty 2) None nil) (match b (Some it) (put! it :qty 3) None nil)))"#,
        // a borrow of a vector of the function's own, given back
        r#"(contract f [] Option<Ref<mut Item>> "Gives back a borrow of its own vector.")
(def f (fn [] (var items [(Item :name "a" :qty 1)]) (find! items "a")))"#,
        // a parameter that is only lent to read
        r#"(contract peek [Vector<Item>] Option<Ref<mut Item>> "A changeable borrow of what was lent to read.")
(def peek (fn [items] (Some (get items 0))))"#,
        // a vector holds them, as Rust's `Vec<&mut T>` does, and nothing
        // deeper: a vector of vectors of them is still refused
    ];
    for case in cases {
        let source = format!("{FIND}\n{case}");
        let diagnostic = crate::support::failure(&source);
        assert!(
            matches!(diagnostic.kind, Kind::Error(_)),
            "{source}\n{}",
            run(&source).text
        );
    }
    // a clone of it is the item itself, owned, as Rust's `.cloned()`
    // gives: no second owner of the borrow
    let source = format!(
        r#"{FIND}
(contract f [] nil "Copies what the borrow points at.")
(def f (fn [] (var items [(Item :name "a" :qty 1)]) (def a (find! items "a")) (def b (clone a)) (println (show b))))
(f)"#
    );
    assert_eq!(
        crate::support::printed_lines(&run(&source).events),
        [r#"(Some (Item :name "a" :qty 1))"#]
    );
}

// A function that gives a `Ref<mut>` may give the one another function
// gave it, or work out which to give, as Rust's
// `fn second(items: &mut Vec<Item>) -> &mut Item { first(items) }` may

#[test]
fn a_ref_mut_result_is_worked_out_by_a_call_an_if_or_a_match() {
    let lines = printed(
        r#"(contract Item (struct [name:str qty:i64]) "A thing in stock.")
(contract first! [mut Vector<Item>] Ref<mut Item> "The first item, to change.")
(def first! (fn [items] (get items 0)))
(contract second! [mut Vector<Item>] Ref<mut Item> "Through another function.")
(def second! (fn [items] (first! items)))
(contract pick! [mut Vector<Item> bool] Ref<mut Item> "The first or the last item.")
(def pick! (fn [items front] (if front (get items 0) (get items (- (len items) 1)))))
(contract main [] nil "Runs.")
(def main (fn []
  (var items [(Item :name "a" :qty 1) (Item :name "b" :qty 2)])
  (put! (second! items) :qty 5)
  (put! (pick! items false) :qty 7)
  (def it (pick! items true))
  (push! (get it :name) "!")
  (println (show items))))
(main)"#,
    );
    assert_eq!(
        lines,
        [r#"[(Item :name "a!" :qty 5) (Item :name "b" :qty 7)]"#]
    );
}

#[test]
fn a_ref_mut_result_still_points_into_a_mut_parameter() {
    use aba_core::errors::diagnostic::Kind;
    let cases = [
        // a vector of the function's own
        r#"(contract first! [mut Vector<i64>] Ref<mut i64> "The first number.")
(def first! (fn [v] (get v 0)))
(contract f! [mut Vector<i64>] Ref<mut i64> "Gives a borrow of its own vector.")
(def f! (fn [v] (var mine [1]) (first! mine)))"#,
        // a parameter that is only lent to read
        r#"(contract first! [mut Vector<i64>] Ref<mut i64> "The first number.")
(def first! (fn [v] (get v 0)))
(contract f [Vector<i64>] Ref<mut i64> "Changes what it was lent to read.")
(def f (fn [v] (first! v)))"#,
        // two borrows to change, of one vector, alive at once
        r#"(contract first! [mut Vector<i64>] Ref<mut i64> "The first number.")
(def first! (fn [v] (get v 0)))
(contract f [] nil "Holds two.")
(def f (fn [] (var v [1 2]) (def a (first! v)) (def b (first! v)) (set! a 5) (set! b 6)))"#,
    ];
    for case in cases {
        let diagnostic = crate::support::failure(case);
        assert!(
            matches!(diagnostic.kind, Kind::Error(_)),
            "{case}\n{}",
            run(case).text
        );
    }
}

// A value made in place is lent to a parameter written `Ref<T>`, as
// Rust's `px(&Point { x: 1, y: 2 })`: it is held until the block ends

#[test]
fn a_value_made_in_place_is_lent_to_a_ref_parameter() {
    let lines = printed(
        r#"@(derive Copy) (contract Point (struct [x:i64 y:i64]) "A point.")
(contract Noisy (struct [name:str]) "Says when dropped.")
(impl Drop Noisy (def drop! (fn [n] (println (get n :name)) nil)))
(contract px [Ref<Point>] Ref<i64> "x, lent.")
(def px (fn [p] (get p :x)))
(contract name-len [Ref<Noisy>] usize "How long its name is.")
(def name-len (fn [n] (len (get n :name))))
(contract main [] nil "Runs.")
(def main (fn []
  (println (show (px (Point :x 1 :y 2))))
  (println (show (name-len (Noisy :name "temp"))))
  (println "end")))
(main)"#,
    );
    assert_eq!(lines, ["1", "4", "temp", "end"]);
}

// A var that holds a borrow to change is a cursor: set to another such
// borrow, it points there, as Rust's `at = rest`
fn rejected(source: &str, code: aba_core::errors::codes::Code) {
    let diagnostic = crate::support::failure(source);
    assert_eq!(
        crate::support::borrow_class(diagnostic.kind),
        crate::support::borrow_class(aba_core::errors::diagnostic::Kind::Error(code)),
        "{source}\n{}",
        run(source).text
    );
}

const CELLS: &str = r#"(contract List (variant Nil (Cons i64 List)) "A linked list.")
(contract Node (struct [value:i64 next:Option<Node>]) "A cell.")
(contract Pair (struct [left:Vector<i64> right:Vector<i64>]) "Two vectors.")
"#;

#[test]
fn a_cursor_that_may_change_moves_along() {
    let lines = printed(&format!(
        r#"{CELLS}
(contract push-back! [mut List i64] nil "Adds at the end, with a cursor that moves along.")
(def push-back! (fn [l x]
  (var at:Ref<mut List> l)
  (loop
    (match at
      List/Nil (break)
      (List/Cons _ rest) (set! at rest)))
  (set! at (List/Cons x List/Nil))))
(contract bump! [mut List] i64 "Changes each item on the way, and adds them up.")
(def bump! (fn [l]
  (var at:Ref<mut List> l)
  (var total 0)
  (loop
    (match at
      List/Nil (break)
      (List/Cons v rest) (do (set! total (+ total v)) (set! v (+ v 10)) (set! at rest))))
  total))
(contract add! [mut Node i64] nil "Adds a cell at the end, through the cells' fields.")
(def add! (fn [n x]
  (var at:Ref<mut Option<Node>> (get n :next))
  (loop
    (match at
      None (break)
      (Some cell) (set! at (get cell :next))))
  (set! at (Some (Node :value x :next None)))))
(contract past! [mut Node] nil "Moves the cursor past a cell, then changes that cell's other field.")
(def past! (fn [n]
  (var at:Ref<mut Option<Node>> (get n :next))
  (match at
    None nil
    (Some cell) (do
      (set! at (get cell :next))
      (set! at None)
      (put! cell :value 9)))))
(contract apart! [mut Pair mut Pair] nil "A part borrowed through the cursor outlasts the cursor's move.")
(def apart! (fn [p q]
  (var at:Ref<mut Pair> p)
  (def part:Ref<mut Vector<i64>> (get at :left))
  (def other:Ref<mut Pair> q)
  (set! at other)
  (push! (get at :left) 2)
  (push! part 1)))
(contract f [] nil "Runs them.")
(def f (fn []
  (var l List/Nil)
  (push-back! l 1)
  (push-back! l 2)
  (println (show (bump! l)))
  (println (show l))
  (var n (Node :value 0 :next None))
  (add! n 1)
  (add! n 2)
  (past! n)
  (println (show n))
  (var p (Pair :left [] :right []))
  (var q (Pair :left [] :right []))
  (apart! p q)
  (println (show [(len (get p :left)) (len (get q :left))]))))
(f)"#
    ));
    assert_eq!(
        lines,
        [
            "3",
            "(List/Cons 11 (List/Cons 12 List/Nil))",
            "(Node :value 0 :next (Some (Node :value 9 :next None)))",
            "[1 1]"
        ]
    );
}

#[test]
fn a_cursor_borrows_what_it_points_into() {
    use aba_core::errors::codes::Code;
    let cases = [
        // pointed at a place that ends before the cursor does
        (
            r#"(contract f! [mut Vector<i64>] nil "F.")
(def f! (fn [a]
  (var at:Ref<mut Vector<i64>> a)
  (do (var tmp [9]) (def r:Ref<mut Vector<i64>> tmp) (set! at r))
  (push! at 1)))"#,
            Code::BorrowConflict,
        ),
        // what it now points into is used while the cursor still is
        (
            r#"(contract f! [mut Vector<i64> mut Vector<i64>] nil "F.")
(def f! (fn [a b]
  (var at:Ref<mut Vector<i64>> a)
  (def r:Ref<mut Vector<i64>> b)
  (set! at r)
  (push! b 2)
  (push! at 1)))"#,
            Code::BorrowConflict,
        ),
        // pointed elsewhere in one branch only, it may still point here
        (
            r#"(contract f! [mut Vector<i64> mut Vector<i64> bool] nil "F.")
(def f! (fn [a b flag]
  (var at:Ref<mut Vector<i64>> a)
  (def r:Ref<mut Vector<i64>> b)
  (if flag (set! at r) nil)
  (push! a 5)
  (push! at 1)))"#,
            Code::BorrowConflict,
        ),
        // and a part borrowed through it may still be a part of what it
        // points into
        (
            r#"(contract f! [mut Pair mut Pair bool] nil "F.")
(def f! (fn [p q flag]
  (var at:Ref<mut Pair> p)
  (def part:Ref<mut Vector<i64>> (get at :left))
  (def other:Ref<mut Pair> q)
  (if flag (set! at other) nil)
  (push! (get at :left) 2)
  (push! part 1)))"#,
            Code::BorrowConflict,
        ),
        // the cell the cursor points into cannot be made anew
        (
            r#"(contract f! [mut Node] nil "F.")
(def f! (fn [n]
  (var at:Ref<mut Option<Node>> (get n :next))
  (match at
    None nil
    (Some cell) (do
      (set! at (get cell :next))
      (set! cell (Node :value 9 :next None))
      (set! at None)))))"#,
            Code::BorrowConflict,
        ),
        // nor the list emptied
        (
            r#"(contract f! [mut List] nil "F.")
(def f! (fn [l]
  (var at:Ref<mut List> l)
  (loop (match at List/Nil (break) (List/Cons _ rest) (set! at rest)))
  (set! l List/Nil)
  (set! at (List/Cons 1 List/Nil))))"#,
            Code::BorrowConflict,
        ),
        // what the old place was borrowed through is still borrowed
        (
            r#"(contract f! [mut Pair mut Pair] nil "F.")
(def f! (fn [p q]
  (var at:Ref<mut Pair> p)
  (def part:Ref<mut Vector<i64>> (get at :left))
  (def other:Ref<mut Pair> q)
  (set! at other)
  (push! (get p :left) 2)
  (push! part 1)))"#,
            Code::BorrowConflict,
        ),
        // a name made with def is no cursor: set! writes through it
        (
            r#"(contract f! [mut Vector<i64> mut Vector<i64>] nil "F.")
(def f! (fn [a b]
  (def at:Ref<mut Vector<i64>> a)
  (def r:Ref<mut Vector<i64>> b)
  (set! at r)))"#,
            Code::UseAfterMove,
        ),
    ];
    for (case, code) in cases {
        rejected(&format!("{CELLS}{case}"), code);
    }
}

#[test]
fn a_borrow_to_change_that_was_given_away_cannot_be_written_through() {
    use aba_core::errors::codes::Code;
    // one holder: the name it was given to
    let cases = [
        r#"(contract f! [mut Vector<i64>] nil "F.")
(def f! (fn [a]
  (def keep:Ref<mut Vector<i64>> a)
  (def other:Ref<mut Vector<i64>> keep)
  (set! keep [1])
  (set! other [2])))"#,
        r#"(contract f! [mut Vector<i64> mut Vector<i64>] nil "F.")
(def f! (fn [a b]
  (var at:Ref<mut Vector<i64>> a)
  (def keep:Ref<mut Vector<i64>> b)
  (set! at keep)
  (set! keep [1])
  (set! at [2])))"#,
    ];
    for case in cases {
        rejected(case, Code::UseAfterMove);
    }
}

// A struct with two source names keeps apart what it borrows under each
const PAIRING: &str = r#"(contract Pairing<^a ^b> (struct [left:Ref<^a str> right:Ref<^b str>]) "Two borrows.")
(contract left-of<^a ^b> [Pairing<^a ^b>] Ref<^a str> "The left one.")
(def left-of (fn [p] (get p :left)))
(contract right-of<^a ^b> [Pairing<^a ^b>] Ref<^b str> "The right one.")
(def right-of (fn [p] (get p :right)))
(contract main [] nil "Runs.")
"#;

#[test]
fn a_result_with_one_of_two_source_names_borrows_only_that() {
    // the left borrow outlives what the right one points into, as Rust's
    // `fn left_of<'a, 'b>(p: &Pairing<'a, 'b>) -> &'a str` gives
    let lines = printed(&format!(
        r#"{PAIRING}(def main (fn []
  (def a "left")
  (def l:Ref<str> (do (def b "right") (def p (Pairing :left a :right b)) (left-of p)))
  (def m:Ref<str> (do (def b "right") (def p (Pairing :left a :right b)) (def q p) (left-of q)))
  (println l)
  (println m)))
(main)"#
    ));
    assert_eq!(lines, ["left", "left"]);
}

#[test]
fn a_result_with_one_source_name_still_borrows_what_is_under_it() {
    use aba_core::errors::codes::Code;
    let cases = [
        // the other name's borrow, of a local that ends first
        r#"(def main (fn []
  (def a "left")
  (def l:Ref<str> (do (def b "right") (def p (Pairing :left a :right b)) (right-of p)))
  (println l)))"#,
        // the local is under the name the result has
        r#"(def main (fn []
  (def a "left")
  (def l:Ref<str> (do (def b "right") (def p (Pairing :left b :right a)) (left-of p)))
  (println l)))"#,
        // the struct was changed after it was made
        r#"(def main (fn []
  (def a "left")
  (def l:Ref<str>
    (do (def b "right") (var p (Pairing :left a :right a)) (put! p :left b) (left-of p)))
  (println l)))"#,
        // or may have been made anew
        r#"(def main (fn []
  (def a "left")
  (def l:Ref<str>
    (do (def b "right")
        (var p (Pairing :left a :right a))
        (if (> (len a) 2) (set! p (Pairing :left b :right a)) nil)
        (left-of p)))
  (println l)))"#,
        // what is under the result's name cannot change while it is used
        r#"(def main (fn []
  (var a "left")
  (def b "right")
  (def p (Pairing :left a :right b))
  (def l (left-of p))
  (push! a "!")
  (println l)))"#,
    ];
    for case in cases {
        rejected(&format!("{PAIRING}{case}"), Code::BorrowConflict);
    }
}

// A place that goes through an item of a vector of structs, then into a
// vector of structs that item holds, is the item it names: the evaluator
// once stopped a level short and wrote to the outer vector
#[test]
fn a_struct_in_a_vector_in_a_struct_in_a_vector_is_changed_where_it_is() {
    let lines = printed(
        r#"(contract Dept (struct [name:str staff:Vector<str>]) "A department.")
(contract Org (struct [name:str depts:Vector<Dept>]) "An org.")
(contract Member (struct [name:str n:i64 tag:str]) "A member.")
(contract Team (struct [members:Vector<Member> id:i64]) "A team.")
(contract League (struct [teams:Vector<Team> name:str]) "A league.")
(contract Node (struct [name:str kids:Vector<Node>]) "A tree of names.")
(contract bump! [mut Member] nil "Adds one.")
(def bump! (fn [m] (put! m :n (+ (get m :n) 1))))
(contract kid1! [mut Node] Ref<mut Node> "The first kid, to change.")
(def kid1! (fn [n] (get (get n :kids) 0)))
(contract member! [mut League usize usize] Ref<mut Member> "A member, to change.")
(def member! (fn [lg t m] (get (get (get (get lg :teams) t) :members) m)))
(contract main [] nil "Runs.")
(def main (fn []
  (var orgs [(Org :name "o" :depts [(Dept :name "d1" :staff ["a"]) (Dept :name "d2" :staff [])])])
  (each! [o orgs] (each! [d (get o :depts)] (push! (get d :staff) "new")))
  (println (show orgs))
  (var lg (League :teams [(Team :members [(Member :name "x" :n 1 :tag "t") (Member :name "y" :n 2 :tag "u")] :id 7)
                          (Team :members [(Member :name "z" :n 3 :tag "v")] :id 8)] :name "L"))
  (each! [t (get lg :teams)] (each! [m (get t :members)] (put! m :n (+ (get m :n) 1))))
  (each! [t (get lg :teams)] (each! [m (get t :members)] (bump! m)))
  (def t1:Ref<mut Team> (get (get lg :teams) 0))
  (bump! (get (get t1 :members) 1))
  (put! (member! lg 1 0) :tag "W")
  (println (show lg))
  (var root (Node :name "root" :kids [(Node :name "a" :kids [(Node :name "b" :kids [])])]))
  (put! (kid1! (kid1! root)) :name "B")
  (def k:Ref<mut Node> (get (get root :kids) 0))
  (def g:Ref<mut Node> (get (get k :kids) 0))
  (push! (get g :kids) (Node :name "c" :kids []))
  (put! (get (get (get (get root :kids) 0) :kids) 0) :name "BB")
  (println (show root))))
(main)"#,
    );
    assert_eq!(
        lines,
        [
            r#"[(Org :name "o" :depts [(Dept :name "d1" :staff ["a" "new"]) (Dept :name "d2" :staff ["new"])])]"#,
            r#"(League :teams [(Team :members [(Member :name "x" :n 3 :tag "t") (Member :name "y" :n 5 :tag "u")] :id 7) (Team :members [(Member :name "z" :n 5 :tag "W")] :id 8)] :name "L")"#,
            r#"(Node :name "root" :kids [(Node :name "a" :kids [(Node :name "BB" :kids [(Node :name "c" :kids [])])])])"#
        ]
    );
}

// An item read by its index on the way to a part of it is the item where
// it is, as Rust's `people[a].age`: still a borrow of the vector
#[test]
fn an_item_read_in_a_chain_borrows_the_vector() {
    use aba_core::errors::codes::Code;
    let person = r#"(contract Person (struct [name:str age:i64 tags:Vector<str>]) "A person.")
(contract main [] nil "Runs.")
"#;
    let cases = [
        r#"(def main (fn []
  (var people [(Person :name "a" :age 30 :tags ["x"])])
  (def n:Ref<str> (get (get people 0) :name))
  (push! people (Person :name "b" :age 1 :tags []))
  (println n)))"#,
        r#"(contract tags-of [] Ref<Vector<str>> "A borrow of an item of its own vector.")
(def tags-of (fn [] (def people [(Person :name "a" :age 30 :tags ["x"])]) (get (get people 0) :tags)))"#,
        r#"(def main (fn []
  (var people [(Person :name "a" :age 30 :tags ["x"])])
  (each [t (get (get people 0) :tags)] (push! people (Person :name (clone t) :age 1 :tags [])))))"#,
    ];
    for case in cases {
        rejected(&format!("{person}{case}"), Code::BorrowConflict);
    }
    // an index with no item panics, as Rust's does
    let result = run(&format!(
        "{person}(def main (fn [] (def people [(Person :name \"a\" :age 30 :tags [])]) (println (show (get (get people 9) :age)))))\n(main)"
    ));
    assert_eq!(result.outcome, Outcome::Failed, "{}", result.text);
    assert!(
        result.text.contains("index 9 is out of range"),
        "{}",
        result.text
    );
}

// A borrow last used in what a `match` matches is done before the arms
// run; one an arm still uses is not
#[test]
fn a_borrow_used_in_or_after_an_arm_still_holds() {
    use aba_core::errors::codes::Code;
    let first = r#"(contract first [Vector<str>] Option<Ref<str>> "Item 0, lent.")
(def first (fn [v] (get v 0)))
(contract add! [mut Vector<str>] nil "Adds a text.")
(def add! (fn [v] (push! v "z")))
(contract main [] nil "Runs.")
"#;
    let cases = [
        // the pattern's name, used after the change
        r#"(def main (fn [] (var v ["a"]) (match (first v) (Some x) (do (add! v) (println x)) None nil)))"#,
        // the matched name, used in the arm after the change
        r#"(def main (fn [] (var v ["a"]) (def x:Ref<str> (get v 0)) (match x "a" (do (push! v "c") (println x)) _ nil)))"#,
        // or after the match
        r#"(def main (fn [] (var v ["a"]) (def x:Ref<str> (get v 0)) (match x "a" (push! v "c") _ nil) (println x)))"#,
        // in a match inside the arm
        r#"(def main (fn [] (var v ["a"]) (match (first v) (Some x) (match x "a" (do (add! v) (println x)) _ nil) None nil)))"#,
        // a part of the matched value, used after the value is set
        r#"(def main (fn [] (var o (Some "a")) (match o (Some x) (do (set! o None) (println x)) None nil)))"#,
    ];
    for case in cases {
        rejected(&format!("{first}{case}"), Code::BorrowConflict);
    }
}

// A contract may write a struct with other source names than the
// struct's own: a part read out of it is under the name written there
#[test]
fn a_part_of_a_struct_written_with_other_source_names_keeps_its_side() {
    let lines = printed(
        r#"(contract Pairing<^a ^b> (struct [left:Ref<^a str> right:Ref<^b str>]) "Two borrows.")
(contract left-of<^x ^y> [Pairing<^x ^y>] Ref<^x str> "The left one.")
(def left-of (fn [p] (get p :left)))
(contract by-match<^x ^y> [Pairing<^y ^x>] Ref<^x str> "The right one, written with the names swapped.")
(def by-match (fn [p] (match p (Pairing :right r) r)))
(contract make<^x ^y> [^x str ^y str] Pairing<^x ^y> "Makes one.")
(def make (fn [a b] (Pairing :left a :right b)))
(contract main [] nil "Runs.")
(def main (fn []
  (def a "left")
  (def b "right")
  (def p (Pairing :left a :right b))
  (println (left-of p))
  (println (by-match p))
  (println (left-of (make a b)))))
(main)"#,
    );
    assert_eq!(lines, ["left", "right", "left"]);
}

// A borrow to change that a function puts into another value lent to it
// points at the caller's value once the call ends
#[test]
fn a_borrow_to_change_kept_by_a_lent_option_points_at_the_callers_value() {
    let lines = printed(
        // the borrow o keeps is v's: the contract names it, as Rust's
        // `fn aim<'a>(o: &mut Option<&'a mut Vec<i64>>, v: &'a mut Vec<i64>)`
        r#"(contract aim!<^a> [mut Option<Ref<^a mut Vector<i64>>> ^a mut Vector<i64>] nil "Points it at v.")
(def aim! (fn [o v] (set! o (Some v))))
(contract use! [own Option<Ref<mut Vector<i64>>> mut Vector<i64>] nil "Pushes through it.")
(def use! (fn [o other] (match o (Some c) (push! c 4) None nil)))
(contract main [] nil "Runs.")
(def main (fn []
  (var second [1 2 3])
  (var third [7 8 9])
  (var o:Option<Ref<mut Vector<i64>>> None)
  (aim! o second)
  (use! o third)
  (println (show second))
  (println (show third))
  (var p:Option<Ref<mut Vector<i64>>> None)
  (aim! p third)
  (match p (Some c) (push! c 5) None nil)
  (println (show third))))
(main)"#,
    );
    assert_eq!(lines, ["[1 2 3 4]", "[7 8 9]", "[7 8 9 5]"]);
}

// A name made with nothing saying what it holds is typed by a later use
// in its block, as Rust types `let mut out = Vec::new();`
#[test]
fn a_name_is_typed_by_a_later_use_in_its_block() {
    let lines = printed(
        r#"(contract total [Vector<i64>] i64 "Sums.")
(def total (fn [v] (var t 0) (each [x v] (set! t (+ t x))) t))
(contract most [Vector<u64>] usize "How many sizes.")
(def most (fn [v] (len v)))
(contract evens [i64] Vector<i64> "The even numbers below n.")
(def evens (fn [n]
  (var out [])
  (var i 0)
  (while (< i n) (push! out i) (set! i (+ i 2)))
  out))
(contract main [] nil "Runs.")
(def main (fn []
  (var out [])
  (push! out 1)
  (push! out 2)
  (println (show out))
  (var best None)
  (each [x (evens 7)] (set! best (Some x)))
  (println (show best))
  (def none [])
  (println (show (total none)))
  (var grid [])
  (push! grid [])
  (push! (get grid 0) 1)
  (println (show grid))
  (var seen [])
  (def add (fn [x:i64] (push! seen x)))
  (add 3)
  (println (show seen))
  (var r (Ok 1))
  (set! r (Err "bad"))
  (println (show r))
  (var sizes [])
  (push! sizes 1)
  (println (show (most sizes)))))
(main)"#,
    );
    assert_eq!(
        lines,
        [
            "[1 2]",
            "(Some 6)",
            "0",
            "[[1]]",
            "[3]",
            "(Err \"bad\")",
            "1"
        ]
    );
}

// A plain value set through an arm's name is written to what the borrow
// points at, as Rust's `*b = n`: the borrow is not pointed at the value
#[test]
fn a_value_set_through_an_arms_name_is_written_not_pointed_at() {
    let lines = printed(
        r#"(contract main [] nil "Runs.")
(def main (fn []
  (var a 5)
  (var best:Option<Ref<mut i64>> (Some a))
  (var n 0)
  (while (< n 3) (set! n (+ n 2)))
  (match best (Some b) (set! b n) None nil)
  (println (show a))
  (println (show n))))
(main)"#,
    );
    assert_eq!(lines, ["4", "4"]);
}
