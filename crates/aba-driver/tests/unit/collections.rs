//! aba/collections: Map, Deque and Heap, written in Aba; and the contract
//! file for Set, whose bodies are left to write.

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::Kind;
use aba_driver::session::Outcome;

use crate::support::{failure, run};

fn last(source: &str) -> String {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    result.text.lines().last().unwrap_or("").to_string()
}

const WORDS: &str = r#"(import aba/collections/map)
(var m:map/Map<str i64> (map/new))
(map/insert! m "a" 1)
(map/insert! m "b" 2)
(map/insert! m "a" 3)"#;

#[test]
fn a_map_keeps_one_value_per_key() {
    let cases = [
        ("(map/lookup m \"a\")", "(Some 3):Option<Ref<^map i64>>"),
        ("(map/lookup m \"z\")", "None:Option<Ref<^map i64>>"),
        ("(map/size m)", "2:usize"),
        ("(map/has? m \"b\")", "true:bool"),
        ("(map/remove! m \"a\")", "(Some 3):Option<i64>"),
        ("(map/remove! m \"a\")\n(map/has? m \"a\")", "false:bool"),
        ("(map/remove! m \"a\")\n(map/size m)", "1:usize"),
        ("(len (map/keys m))", "2:usize"),
        ("(vector/fold (map/values m) 0 (fn [t x] (+ t x)))", "5:i64"),
    ];
    for (source, expected) in cases {
        let source = format!("{WORDS}\n(import aba/vector)\n{source}");
        assert_eq!(last(&source), expected, "{source}");
    }
}

#[test]
fn a_map_grows_and_takes_any_hash_key() {
    let many = r#"(import aba/collections/map)
(var m:map/Map<i64 i64> (map/new))
(for [i 0 2000] (map/insert! m i (* i i)))
(for [i 0 1000] (map/remove! m (* 2 i)))
(do (print (show (map/size m))) (print " ") (print (show (map/lookup m 41))) (print " ") (println (show (map/lookup m 40))))"#;
    assert_eq!(last(many), "1000 (Some 1681) None");
    let points = r#"@(derive Equal Hash)
(contract Point (struct [x:i64 y:i64]) "A point.")
(import aba/collections/map)
(var seen:map/Map<Point str> (map/new))
(map/insert! seen (Point :x 1 :y 2) "home")
(map/lookup seen (Point :x 1 :y 2))"#;
    assert_eq!(last(points), r#"(Some "home"):Option<Ref<^map str>>"#);
    let not_hash = "(import aba/collections/map)\n(var m:map/Map<f64 i64> (map/new))";
    assert_eq!(failure(not_hash).kind, Kind::Error(Code::MissingTrait));
}

#[test]
fn a_deque_adds_and_takes_at_both_ends() {
    let source = r#"(import aba/collections/deque)
(var d:deque/Deque<i64> (deque/new))
(deque/push-back! d 2)
(deque/push-back! d 3)
(deque/push-front! d 1)
(do (print (show (deque/size d))) (print " ") (print (show (deque/peek-front d))) (print " ") (println (show (deque/peek-back d))))
(do (print (show (deque/pop-front! d))) (print " ") (print (show (deque/pop-back! d))) (print " ") (print (show (deque/pop-front! d))) (print " ") (println (show (deque/pop-front! d))))"#;
    let ran = run(source);
    assert_eq!(ran.outcome, Outcome::Ran, "{}", ran.text);
    let lines: Vec<&str> = ran.text.lines().filter(|l| !l.starts_with("d:")).collect();
    assert_eq!(
        lines,
        ["3 (Some 1) (Some 3)", "(Some 1) (Some 3) (Some 2) None"]
    );
}

/// Popping at alternate ends keeps the order and stays cheap: data that
/// picks the end, as a sliding-window maximum's does, cannot make every pop
/// move the whole deque.
#[test]
fn a_deque_popped_at_alternate_ends_stays_quick() {
    let source = r#"(import aba/collections/deque)
(var d:deque/Deque<i64> (deque/new))
(for [i 0 6000] (deque/push-back! d i))
(var front 0)
(var back 5999)
(var ok true)
(for [i 0 3000]
  (match (deque/pop-front! d) (Some v) (when (!= v front) (set! ok false)) None (set! ok false))
  (set! front (+ front 1))
  (match (deque/pop-back! d) (Some v) (when (!= v back) (set! ok false)) None (set! ok false))
  (set! back (- back 1)))
(do (print (show ok)) (print " ") (println (show (deque/size d))))"#;
    let started = std::time::Instant::now();
    assert_eq!(last(source), "true 0");
    // moving the whole deque on each pop takes several seconds here
    let took = started.elapsed();
    assert!(took < std::time::Duration::from_millis(1500), "{took:?}");
}

#[test]
fn a_heap_gives_the_smallest_first() {
    let source = r#"(import aba/collections/heap)
(var h:heap/Heap<i64> (heap/new))
(each [x [5 3 8 1 9 2]] (heap/add! h x))
(do (print (show (heap/peek-min h))) (print " ") (println (show (heap/size h))))
(var order:Vector<i64> [])
(while (> (heap/size h) 0)
  (match (heap/pop-min! h) (Some x) (push! order x) None nil))
(println (show order))"#;
    let ran = run(source);
    assert_eq!(ran.outcome, Outcome::Ran, "{}", ran.text);
    let lines: Vec<&str> = ran.text.lines().filter(|l| !l.contains(':')).collect();
    assert_eq!(lines, ["(Some 1) 6", "[1 2 3 5 8 9]"]);
}

#[test]
fn set_has_contracts_waiting_for_their_bodies() {
    let error = failure("(import aba/collections/set)");
    assert_eq!(error.kind, Kind::Error(Code::BadForm));
    assert!(error.note.unwrap_or_default().contains("`insert!`"));
}
