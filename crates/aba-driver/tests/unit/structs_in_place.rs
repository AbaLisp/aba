//! Structs kept in place: a struct of plain data is its fields' values in
//! its frame, as in Rust. Each program here printed the same before that
//! change, and must print the same after it.

use aba_driver::session::Outcome;

use crate::support::run;

/// The lines a program printed, after checking it ran.
fn printed(source: &str) -> Vec<String> {
    let result = run(source);
    assert_eq!(result.outcome, Outcome::Ran, "{source}\n{}", result.text);
    crate::support::printed_lines(&result.events)
}

#[test]
fn structs_in_locals_nest_change_and_return_as_before() {
    let source = r#"@(derive Equal) (contract Point (struct [x:i64 y:i64]) "A point.")
(contract Line (struct [a:Point b:Point]) "Two points.")
(contract E (struct []) "Nothing.")
(contract mid [Line] Point "The middle.")
(defn mid [l] (Point :x (/ (+ (get (get l :a) :x) (get (get l :b) :x)) 2) :y (get (get l :b) :y)))
(contract f [] str "Locals, nesting, set!, put!, returns.")
(defn f []
  (var l (Line :a (Point :x 0 :y 0) :b (Point :x 10 :y 4)))
  (def m (mid l))
  (put! l :a m)
  (var q (clone (get l :b)))
  (set! q (Point :x 7 :y 8))
  (def e (E))
  (println (show (get l :a))) (println (show (get l :b))) (println (show q))
  (println (show e))
  (show (get (get l :a) :y)))
(println (f))
(def top (Point :x 1 :y 2))
(println (show top))
(var tv (Point :x 3 :y 4))
(put! tv :y 9)
(println (show tv))
(println (show (== (Point :x 1 :y 2) top)))
(println (show (E)))"#;
    assert_eq!(
        printed(source),
        [
            r#"(Point :x 5 :y 4)"#,
            r#"(Point :x 10 :y 4)"#,
            r#"(Point :x 7 :y 8)"#,
            r#"(E)"#,
            r#"4"#,
            r#"(Point :x 1 :y 2)"#,
            r#"(Point :x 3 :y 9)"#,
            r#"true"#,
            r#"(E)"#
        ]
    );
}

#[test]
fn borrows_and_lends_of_structs_reach_the_same_values() {
    let source = r#"@(derive Equal) (contract Point (struct [x:i64 y:i64]) "A point.")
(contract Line (struct [a:Point b:Point]) "Two points.")
(contract E (struct []) "Nothing.")
(contract x-of! [mut Point] Ref<mut i64> "x.")
(defn x-of! [p] (get p :x))
(contract a-of! [mut Line] Ref<mut Point> "a.")
(defn a-of! [l] (get l :a))
(contract at! [mut Vector<Point> usize] Ref<mut Point> "Item.")
(defn at! [v i] (get v i))
(contract bump! [mut Point] nil "Changes p.")
(defn bump! [p] (put! p :x (+ (get p :x) 100)) nil)
(contract g [] str "Borrows and lends.")
(defn g []
  (var p (Point :x 1 :y 2))
  (do (def r (x-of! p)) (set! r 5))
  (bump! p)
  (var l (Line :a (Point :x 1 :y 1) :b (Point :x 2 :y 2)))
  (do (def ra (a-of! l)) (put! ra :y 50) (set! ra (Point :x 9 :y 9)))
  (do (def ra (a-of! l)) (put! ra :x 77))
  (var v [(Point :x 0 :y 0) (Point :x 1 :y 1)])
  (do (def r (at! v 1)) (put! r :x 41) (bump! r))
  (def old (replace! p (Point :x -1 :y -1)))
  (println (show p)) (println (show old)) (println (show (get l :a)))
  (println (show (get l :b)))
  (show v))
(println (g))"#;
    assert_eq!(
        printed(source),
        [
            r#"(Point :x -1 :y -1)"#,
            r#"(Point :x 105 :y 2)"#,
            r#"(Point :x 77 :y 9)"#,
            r#"(Point :x 2 :y 2)"#,
            r#"[(Point :x 0 :y 0) (Point :x 141 :y 1)]"#
        ]
    );
}

#[test]
fn structs_flow_through_matches_channels_closures_and_drops() {
    let source = r#"@(derive Equal) (contract Point (struct [x:i64 y:i64]) "A point.")
(contract Line (struct [a:Point b:Point]) "Two points.")
(contract E (struct []) "Nothing.")
(contract Noisy (struct [id:i64]) "Says when it goes.")
(impl Drop Noisy (defn drop! [n] (println (show [-1 (get n :id)]))))
(contract eat [own Noisy] nil "Takes it.")
(defn eat [n] nil)
(contract h [] str "Matches, closures, channels, drops.")
(defn h []
  (def v [(Point :x 1 :y 2) (Point :x 3 :y 4)])
  (def first (match (get v 0) (Some p) (clone p) None (Point :x 0 :y 0)))
  (def ch:Chan<Point> (chan 2))
  (send! ch (Point :x 5 :y 6))
  (def taken (select [p (take! ch)] p _ (Point :x 0 :y 0)))
  (def k (fn [] (get first :y)))
  (def a (Noisy :id 1))
  (def b (Noisy :id 2))
  (eat b)
  (var c (Noisy :id 3))
  (set! c (Noisy :id 4))
  (var total 0)
  (each [p v] (set! total (+ total (get p :x))))
  (println (show first)) (println (show taken))
  (println (show [(k) total]))
  (show (if (< total 3) first taken)))
(println (h))
(println "after")"#;
    assert_eq!(
        printed(source),
        [
            r#"[-1 2]"#,
            r#"[-1 3]"#,
            r#"(Point :x 1 :y 2)"#,
            r#"(Point :x 5 :y 6)"#,
            r#"[2 4]"#,
            r#"[-1 4]"#,
            r#"[-1 1]"#,
            r#"(Point :x 5 :y 6)"#,
            r#"after"#
        ]
    );
}

#[cfg(target_os = "linux")]
#[test]
fn c_structs_in_locals_cross_to_c_and_back() {
    let source = r#"@(extern "C" :size 16)
(contract Timespec (struct [sec:i64 nsec:i64]) "C's struct timespec.")
@(extern "C" "" "clock_gettime")
(contract clock-gettime! [i32 mut Timespec] i32 "Now.")
(contract now [] bool "Reads the clock into a struct local.")
(defn now [] (var t (Timespec :sec 0 :nsec 0)) (clock-gettime! 0 t) (< 0 (get t :sec)))
(println (show (now)))
@(extern "C" :size 8)
(contract DivT (struct [quot:i32 rem:i32]) "C's div_t.")
@(extern "C" "" "div")
(contract c-div [i32 i32] DivT "Divides.")
(contract d [] str "A C struct result in a local.")
(defn d [] (def r (c-div 17 5)) (show [(get r :quot) (get r :rem)]))
(println (d))"#;
    assert_eq!(printed(source), [r#"true"#, r#"[3 2]"#]);
}

#[test]
fn structs_through_traits_generics_dreads_and_top_level_names() {
    let source = r#"@(derive Equal Copy) (contract Point (struct [x:i64 y:i64]) "A point.")
(contract Tag (struct [n:i64]) "Says when it goes.")
(impl Drop Tag (defn drop! [t] (println (show [-1 (get t :n)]))))
(trait Area "Has an area." (contract area [Self] i64 "Its area."))
(impl Area Point (defn area [p] (* (get p :x) (get p :y))))
(impl Show Point (defn show [p] (show [(get p :x) (get p :y)])))
(contract twice<T:Copy> [T] Vector<T> "Two of it.")
(defn twice [x] [x x])
(contract walk [Point i64] Point "Steps n times.")
(defn walk [p n] (if (== n 0) p (walk (Point :x (+ (get p :x) 1) :y (get p :y)) (- n 1))))
(contract parse [bool] Result<Point str> "Maybe a point.")
(defn parse [ok] (if ok (Ok (Point :x 4 :y 5)) (Err "no")))
(contract use-try [bool] Result<i64 str> "Tries.")
(defn use-try [ok] (def p (try (parse ok))) (Ok (get p :y)))
(contract tags [] i64 "Drops through break and return.")
(defn tags []
  (var i 0)
  (loop (def t (Tag :n i)) (set! i (+ i 1)) (if (< i 3) nil (break)))
  (def kept (Tag :n 10))
  (if (< i 5) (return i) nil)
  0)
(println (show (area (Point :x 3 :y 4))))
(println (show (Point :x 1 :y 2)))
(println (show (twice (Point :x 7 :y 7))))
(println (show (walk (Point :x 0 :y 9) 50)))
(println (show [(use-try true) (use-try false)]))
(println (show (tags)))
(def d (dread (fn [] (do (yield) (Point :x 8 :y 8)))))
(println (show (resume d)))
(println (show (resume d)))
(def g (Point :x 2 :y 3))
(contract sum [Point] i64 "x + y.")
(defn sum [p] (+ (get p :x) (get p :y)))
(println (show (sum g)))
(var gp (Point :x 1 :y 1))
(contract grow! [mut Point] nil "Grows.")
(defn grow! [p] (put! p :y 99) nil)
(grow! gp)
(println (show gp))"#;
    assert_eq!(
        printed(source),
        [
            r#"12"#,
            r#"[1 2]"#,
            r#"[(Point :x 7 :y 7) (Point :x 7 :y 7)]"#,
            r#"[50 9]"#,
            r#"[(Ok 5) (Err "no")]"#,
            r#"[-1 0]"#,
            r#"[-1 1]"#,
            r#"[-1 2]"#,
            r#"[-1 10]"#,
            r#"3"#,
            r#"None"#,
            r#"(Some (Point :x 8 :y 8))"#,
            r#"5"#,
            r#"[1 99]"#
        ]
    );
}

#[test]
fn vectors_of_structs_keep_them_in_one_block_as_before() {
    let source = r#"@(derive Equal Hash) (contract Point (struct [x:i64 y:i64]) "A point.")
(contract Tag (struct [n:i64]) "Says when it goes.")
(impl Drop Tag (defn drop! [t] (println (show [-1 (get t :n)]))))
(contract at! [mut Vector<Point> usize] Ref<mut Point> "Item i.")
(defn at! [v i] (get v i))
(contract y-at! [mut Vector<Point> usize] Ref<mut i64> "Item i's y.")
(defn y-at! [v i] (get (get v i) :y))
(contract peek [Vector<Point> usize] Ref<Point> "Item i, read.")
(defn peek [v i] (get v i))
(contract bump! [mut i64] nil "Adds one.")
(defn bump! [n] (set! n (+ n 1)) nil)
(contract shift! [mut Point] nil "Moves it.")
(defn shift! [p] (put! p :x (+ (get p :x) 1000)) nil)
(contract r [] str "Vectors of points.")
(defn r []
  (var v:Vector<Point> [])
  (for [i 0 5] (push! v (Point :x i :y (* i i))))
  (put! v 1 (Point :x 11 :y 111))
  (def popped (pop! v))
  (println (show popped))
  (println (show (get v 2)))
  (println (show (get v 9)))
  (println (show (len v)))
  (var sum 0)
  (each [p v] (set! sum (+ sum (get p :y))))
  (println (show sum))
  (do (def q (at! v 0)) (put! q :y 7) (shift! q))
  (do (def q (at! v 3)) (set! q (Point :x 33 :y 333)))
  (do (def q (at! v 2)) (def old (replace! q (Point :x 22 :y 222))) (println (show old)))
  (do (def yy (y-at! v 1)) (set! yy 5) (bump! yy))
  (println (show (peek v 1)))
  (println (show (== v [(Point :x 1000 :y 7) (Point :x 11 :y 6) (Point :x 22 :y 222) (Point :x 33 :y 333)])))
  (println (show (== (hash v) (hash [(Point :x 1000 :y 7) (Point :x 11 :y 6) (Point :x 22 :y 222) (Point :x 33 :y 333)]))))
  (def nested [[(Point :x 1 :y 1)] []])
  (println (show nested))
  (def ch:Chan<Vector<Point>> (chan 1))
  (send! ch v)
  (def back (take! ch))
  (do (def tags [(Tag :n 1) (Tag :n 2)]) (println "tags"))
  (show back))
(println (r))
(var gv [(Point :x 1 :y 2)])
(push! gv (Point :x 3 :y 4))
(println (show gv))
(def q (at! gv 1))
(println (show q))"#;
    assert_eq!(
        printed(source),
        [
            r#"(Some (Point :x 4 :y 16))"#,
            r#"(Some (Point :x 2 :y 4))"#,
            r#"None"#,
            r#"4"#,
            r#"124"#,
            r#"(Point :x 2 :y 4)"#,
            r#"(Point :x 11 :y 6)"#,
            r#"true"#,
            r#"true"#,
            r#"[[(Point :x 1 :y 1)] []]"#,
            r#"tags"#,
            r#"[-1 1]"#,
            r#"[-1 2]"#,
            r#"[(Point :x 1000 :y 7) (Point :x 11 :y 6) (Point :x 22 :y 222) (Point :x 33 :y 333)]"#,
            r#"[(Point :x 1 :y 2) (Point :x 3 :y 4)]"#,
            r#"(Point :x 3 :y 4)"#
        ]
    );
}

#[test]
fn arrays_of_c_structs_cross_to_bytes_and_back() {
    let source = r#"@(extern "C" :size 8)
(contract Pair (struct [a:i32 b:i32]) "Two ints.")
@(extern "C" :size 16)
(contract Two (struct [items:Array<Pair 2>]) "Two pairs.")
(def t (Two :items [(Pair :a 1 :b 2) (Pair :a 3 :b 4)]))
@static
(def bytes (unwrap (Bytes t)))
(println (show (len bytes)))
(println (show (Two bytes)))
(contract firsts [] i32 "Reads back.")
(defn firsts [] (match (Two bytes) (Ok back) (match (get (get back :items) 1) (Some p) (get p :b) None 0) (Err _) -1))
(println (show (firsts)))"#;
    assert_eq!(
        printed(source),
        [
            r#"16"#,
            r#"(Ok (Two :items [(Pair :a 1 :b 2) (Pair :a 3 :b 4)]))"#,
            r#"4"#
        ]
    );
}

#[test]
fn options_results_and_variants_of_structs_keep_a_tag_and_their_values() {
    let source = r#"@(derive Equal Hash) (contract Point (struct [x:i64 y:i64]) "A point.")
@(derive Equal) (contract Shape (variant (Dot Point) (Line Point Point) Empty) "A shape.")
(contract Pin (struct [at:Option<Point> n:i64]) "Maybe at a point.")
(contract find [Vector<Point> i64] Option<Point> "The first with x.")
(defn find [v x]
  (var found:Option<Point> None)
  (each [p v] (when (== (get p :x) x) (set! found (Some (clone p)))))
  found)
(contract half [Point] Result<Point str> "Halves when even.")
(defn half [p] (if (== (% (get p :x) 2) 0) (Ok (Point :x (/ (get p :x) 2) :y (get p :y))) (Err "odd")))
(contract size [Shape] i64 "How many points.")
(defn size [s] (match s (Shape/Dot p) (get p :x) (Shape/Line a b) (+ (get a :x) (get b :x)) Shape/Empty 0))
(contract t [] str "Tagged values holding points.")
(defn t []
  (def v [(Point :x 1 :y 2) (Point :x 4 :y 5)])
  (def a (find v 4))
  (def b (find v 9))
  (println (show a)) (println (show b))
  (match a (Some p) (println (show p)) None (println "none"))
  (def h (half (Point :x 8 :y 1)))
  (def h2 (half (Point :x 3 :y 1)))
  (println (show h)) (println (show h2))
  (match h (Ok p) (println (show (get p :x))) (Err e) (println e))
  (def shapes [(Shape/Dot (Point :x 3 :y 3)) (Shape/Line (Point :x 1 :y 1) (Point :x 2 :y 2)) Shape/Empty])
  (var total 0)
  (each [s shapes] (set! total (+ total (size s))))
  (println (show total))
  (println (show shapes))
  (var pin (Pin :at (Some (Point :x 7 :y 7)) :n 1))
  (put! pin :at None)
  (println (show pin))
  (put! pin :at (Some (Point :x 9 :y 9)))
  (println (show (get pin :at)))
  (def opts [(Some (Point :x 1 :y 1)) None])
  (println (show opts))
  (println (show (== (Shape/Dot (Point :x 1 :y 1)) (Shape/Dot (Point :x 1 :y 1)))))
  (println (show (get v 1)))
  (println (show (match (get v 1) (Some p) (get p :y) None -1)))
  (show (size (Shape/Line (Point :x 10 :y 0) (Point :x 20 :y 0)))))
(println (t))
(def top (Some (Point :x 5 :y 6)))
(println (show top))"#;
    assert_eq!(
        printed(source),
        [
            r#"(Some (Point :x 4 :y 5))"#,
            r#"None"#,
            r#"(Point :x 4 :y 5)"#,
            r#"(Ok (Point :x 4 :y 1))"#,
            r#"(Err "odd")"#,
            r#"4"#,
            r#"6"#,
            r#"[(Shape/Dot (Point :x 3 :y 3)) (Shape/Line (Point :x 1 :y 1) (Point :x 2 :y 2)) Shape/Empty]"#,
            r#"(Pin :at None :n 1)"#,
            r#"(Some (Point :x 9 :y 9))"#,
            r#"[(Some (Point :x 1 :y 1)) None]"#,
            r#"true"#,
            r#"(Some (Point :x 4 :y 5))"#,
            r#"5"#,
            r#"30"#,
            r#"(Some (Point :x 5 :y 6))"#
        ]
    );
}

#[test]
fn structs_holding_text_vectors_and_drops_keep_their_order() {
    let source = r#"@(derive Equal) (contract Person (struct [name:str age:i64]) "A person.")
(contract Team (struct [lead:Person members:Vector<Person> tag:str]) "A team.")
(contract Noisy (struct [name:str]) "Says when it goes.")
(impl Drop Noisy (defn drop! [n] (println (get n :name))))
(contract Pair (struct [a:Noisy b:Noisy]) "Two.")
(contract Cell (struct [value:i64 next:Option<Cell>]) "A list cell.")
(contract eat [own Noisy] nil "Takes it.")
(defn eat [n] nil)
(contract rename! [mut Person own str] nil "New name.")
(defn rename! [p name] (put! p :name name) nil)
(contract older [Person] Person "A year on.")
(defn older [p] (Person :name (clone (get p :name)) :age (+ (get p :age) 1)))
(contract h [] str "Structs holding heap values.")
(defn h []
  (var p (Person :name "ada" :age 36))
  (rename! p "Ada")
  (def q (older p))
  (println (show q))
  (var team (Team :lead (older q) :members [p (Person :name "bo" :age 2)] :tag "x"))
  (put! team :members [(Person :name "cy" :age 3)])
  (put! team :tag "core")
  (println (show team))
  (println (show (len (get team :members))))
  (do (def a (Noisy :name "a")) (def b (Noisy :name "b")) (eat a) (println "in"))
  (var c (Noisy :name "c1"))
  (set! c (Noisy :name "c2"))
  (def pair (Pair :a (Noisy :name "pa") :b (Noisy :name "pb")))
  (def ns [(Noisy :name "v1") (Noisy :name "v2")])
  (def cell (Cell :value 1 :next (Some (Cell :value 2 :next None))))
  (println (show cell))
  (println (show (match (get cell :next) (Some n) (get n :value) None 0)))
  (println (show (== q (Person :name "Ada" :age 37))))
  (show (get q :name)))
(println (h))
(println "after")
(def top (Person :name "top" :age 1))
(println (show top))"#;
    assert_eq!(
        printed(source),
        [
            r#"(Person :name "Ada" :age 37)"#,
            r#"(Team :lead (Person :name "Ada" :age 38) :members [(Person :name "cy" :age 3)] :tag "core")"#,
            r#"1"#,
            r#"a"#,
            r#"in"#,
            r#"b"#,
            r#"c1"#,
            r#"(Cell :value 1 :next (Some (Cell :value 2 :next None)))"#,
            r#"2"#,
            r#"true"#,
            r#"v1"#,
            r#"v2"#,
            r#"pa"#,
            r#"pb"#,
            r#"c2"#,
            r#"Ada"#,
            r#"after"#,
            r#"(Person :name "top" :age 1)"#
        ]
    );
}

#[test]
fn structs_held_as_one_value_borrow_change_and_compare_as_before() {
    let source = r#"@(derive Equal Hash) (contract Point (struct [x:i64 y:i64]) "A point.")
@(derive Equal) (contract Line (struct [a:Point b:Point]) "Two points.")
(contract Named (struct [name:str at:Point tags:Vector<str>]) "Held.")
(contract Tag (struct [n:i64]) "Says when it goes.")
(impl Drop Tag (defn drop! [t] (println (show [-1 (get t :n)]))))
(contract x-of! [mut Point] Ref<mut i64> "x.")
(defn x-of! [p] (get p :x))
(contract a-of! [mut Line] Ref<mut Point> "a.")
(defn a-of! [l] (get l :a))
(contract bump! [mut Point] nil "Changes p.")
(defn bump! [p] (put! p :x (+ (get p :x) 100)) nil)
(var gl (Line :a (Point :x 1 :y 1) :b (Point :x 2 :y 2)))
(do (def ra (a-of! gl)) (put! ra :y 50))
(println (show gl))
(do (def ra (a-of! gl)) (set! ra (Point :x 9 :y 9)))
(println (show gl))
(do (def ra (a-of! gl)) (def rx (x-of! ra)) (set! rx 33))
(println (show gl))
(do (def rb (a-of! gl)) (bump! rb))
(println (show gl))
(put! gl :b (Point :x 5 :y 6))
(println (show gl)) (println (show (get gl :b))) (println (show (get (get gl :a) :x)))
(println (show (== gl (Line :a (Point :x 33 :y 9) :b (Point :x 5 :y 6)))))
(println (show (== gl (Line :a (Point :x 33 :y 9) :b (Point :x 5 :y 7)))))
(var nm (Named :name "n" :at (Point :x 1 :y 2) :tags ["a"]))
(contract tag! [mut Named] nil "Tags.")
(defn tag! [n] (put! n :tags ["a" "b"]) (put! n :at (Point :x 7 :y 20)) nil)
(tag! nm)
(println (show nm))
(println (repr nm))
(var t (Tag :n 1))
(set! t (Tag :n 2))
(def ps [(Point :x 1 :y 2) (Point :x 1 :y 2) (Point :x 3 :y 4)])
(println (show (== (get ps 0) (get ps 1))))
(def kept (Some (Point :x 4 :y 4)))
(println (show kept))
(def deep [(Line :a (Point :x 1 :y 2) :b (Point :x 3 :y 4))])
(println (show deep))"#;
    assert_eq!(
        printed(source),
        [
            r#"(Line :a (Point :x 1 :y 50) :b (Point :x 2 :y 2))"#,
            r#"(Line :a (Point :x 9 :y 9) :b (Point :x 2 :y 2))"#,
            r#"(Line :a (Point :x 33 :y 9) :b (Point :x 2 :y 2))"#,
            r#"(Line :a (Point :x 133 :y 9) :b (Point :x 2 :y 2))"#,
            r#"(Line :a (Point :x 133 :y 9) :b (Point :x 5 :y 6))"#,
            r#"(Point :x 5 :y 6)"#,
            r#"133"#,
            r#"false"#,
            r#"false"#,
            r#"(Named :name "n" :at (Point :x 7 :y 20) :tags ["a" "b"])"#,
            r#"(Named :name "n" :at (Point :x 7 :y 20) :tags ["a" "b"])"#,
            r#"[-1 1]"#,
            r#"true"#,
            r#"(Some (Point :x 4 :y 4))"#,
            r#"[(Line :a (Point :x 1 :y 2) :b (Point :x 3 :y 4))]"#
        ]
    );
}

#[test]
fn equal_hash_and_show_read_structs_where_they_are_as_before() {
    let source = r#"@(derive Equal Hash Copy) (contract Point (struct [x:i64 y:i64]) "A point.")
@(derive Equal Hash) (contract Shape (variant (Dot Point) (Seg Point Point) Empty) "A shape.")
@(derive Equal Hash) (contract Named (struct [name:str at:Option<Point> r:Result<Point str> s:Shape]) "Held.")
(contract Loud (struct [n:i64]) "Shown its own way.")
(impl Show Loud (defn show [l] (show [-7 (get l :n)])))
(def p (Point :x 1 :y 2))
(var gp (Point :x 1 :y 2))
(def ps [(Point :x 1 :y 2) (Point :x 5 :y 6)])
(println (show (== (hash p) (hash gp))))
(println (show (== (hash (Some p)) (hash (get ps 0)))))
(println (show (== (hash p) (hash (get ps 1)))))
(def a (Named :name "a" :at None :r (Err "no") :s Shape/Empty))
(def b (Named :name "a" :at (Some p) :r (Ok p) :s (Shape/Seg p p)))
(var gb (Named :name "a" :at (Some p) :r (Ok p) :s (Shape/Seg p p)))
(println (show a)) (println (show b)) (println (repr b))
(println (show [(== a b) (== b gb) (== a a)]))
(println (show [(== (hash b) (hash gb)) (== (hash a) (hash b))]))
(def nb [a b])
(println (show nb))
(println (show (== (hash (get nb 1)) (hash (Some gb)))))
(println (show (Some (Shape/Dot p))))
(println (show (Loud :n 3)))
(println (repr (Loud :n 4)))
(println (show [(Loud :n 5)]))
(def maybe (get ps 7))
(println (show maybe))
(println (show (== maybe None)))
(println (show (== (get ps 1) (Some (Point :x 5 :y 6)))))"#;
    assert_eq!(
        printed(source),
        [
            r#"true"#,
            r#"true"#,
            r#"false"#,
            r#"(Named :name "a" :at None :r (Err "no") :s Shape/Empty)"#,
            r#"(Named :name "a" :at (Some (Point :x 1 :y 2)) :r (Ok (Point :x 1 :y 2)) :s (Shape/Seg (Point :x 1 :y 2) (Point :x 1 :y 2)))"#,
            r#"(Named :name "a" :at (Some (Point :x 1 :y 2)) :r (Ok (Point :x 1 :y 2)) :s (Shape/Seg (Point :x 1 :y 2) (Point :x 1 :y 2)))"#,
            r#"[false true true]"#,
            r#"[true false]"#,
            r#"[(Named :name "a" :at None :r (Err "no") :s Shape/Empty) (Named :name "a" :at (Some (Point :x 1 :y 2)) :r (Ok (Point :x 1 :y 2)) :s (Shape/Seg (Point :x 1 :y 2) (Point :x 1 :y 2)))]"#,
            r#"true"#,
            r#"(Some (Shape/Dot (Point :x 1 :y 2)))"#,
            r#"[-7 3]"#,
            r#"(Loud :n 4)"#,
            r#"[(Loud :n 5)]"#,
            r#"None"#,
            r#"true"#,
            r#"true"#
        ]
    );
}

#[test]
fn structs_with_drops_are_dropped_where_they_are_in_the_same_order() {
    let source = r#"(contract Tag (struct [n:i64]) "Says when it goes.")
(impl Drop Tag (defn drop! [t] (println (show [-1 (get t :n)]))))
(contract Pair (struct [a:Tag b:Tag]) "Two tags.")
(contract Loud (struct [name:str inner:Tag]) "Says when it goes, then its tag.")
(impl Drop Loud (defn drop! [l] (println (show (get l :name)))))
(contract Kind (variant (One Tag) (Two Tag Tag) Zero) "Holds tags.")
(contract make [i64] Tag "A tag.")
(defn make [n] (Tag :n n))
(contract scope [] nil "Locals go at the end.")
(defn scope []
  (def p (Pair :a (Tag :n 1) :b (Tag :n 2)))
  (def l (Loud :name "x" :inner (Tag :n 3)))
  (make 4)
  (Pair :a (Tag :n 5) :b (Tag :n 6))
  (var t (Tag :n 7))
  (set! t (Tag :n 8))
  (def o (Some (Tag :n 9)))
  (def k (Kind/Two (Tag :n 10) (Tag :n 11)))
  (def z Kind/Zero)
  (def r:Result<Tag str> (Ok (Tag :n 12)))
  (println "end")
  nil)
(scope)
(contract vec [] nil "A vector of tags.")
(defn vec []
  (var v [(Tag :n 20) (Tag :n 21)])
  (push! v (Tag :n 22))
  (def popped (pop! v))
  (println "vec end")
  nil)
(vec)
(contract pairs [] nil "A vector of pairs.")
(defn pairs []
  (def v [(Pair :a (Tag :n 30) :b (Tag :n 31)) (Pair :a (Tag :n 32) :b (Tag :n 33))])
  (def louds [(Loud :name "a" :inner (Tag :n 34))])
  (println "pairs end")
  nil)
(pairs)
(var g (Pair :a (Tag :n 40) :b (Tag :n 41)))
(set! g (Pair :a (Tag :n 42) :b (Tag :n 43)))
(def gl (Loud :name "g" :inner (Tag :n 44)))
(println "top end")"#;
    assert_eq!(
        printed(source),
        [
            r#"[-1 4]"#,
            r#"[-1 5]"#,
            r#"[-1 6]"#,
            r#"[-1 7]"#,
            r#"end"#,
            r#"[-1 12]"#,
            r#"[-1 10]"#,
            r#"[-1 11]"#,
            r#"[-1 9]"#,
            r#"[-1 8]"#,
            r#"x"#,
            r#"[-1 3]"#,
            r#"[-1 1]"#,
            r#"[-1 2]"#,
            r#"vec end"#,
            r#"[-1 22]"#,
            r#"[-1 20]"#,
            r#"[-1 21]"#,
            r#"pairs end"#,
            r#"a"#,
            r#"[-1 34]"#,
            r#"[-1 30]"#,
            r#"[-1 31]"#,
            r#"[-1 32]"#,
            r#"[-1 33]"#,
            r#"[-1 40]"#,
            r#"[-1 41]"#,
            r#"top end"#
        ]
    );
}

#[test]
fn vectors_of_structs_push_pop_and_lend_their_fields_as_before() {
    let source = r#"(contract Person (struct [name:str tags:Vector<str>]) "Held.")
(contract tags-of! [mut Vector<Person> usize] Ref<mut Vector<str>> "Tags of one.")
(defn tags-of! [v i] (get (get v i) :tags))
(contract name-of! [mut Vector<Person> usize] Ref<mut str> "Name of one.")
(defn name-of! [v i] (get (get v i) :name))
(contract f [] str "Pushes through a borrow.")
(defn f []
  (var v [(Person :name "a" :tags ["x"]) (Person :name "b" :tags [])])
  (do (def t (tags-of! v 1)) (push! t "y") (push! t "z"))
  (do (def n (name-of! v 0)) (set! n "A"))
  (show v))
(println (f))
(contract Point (struct [x:i64 y:i64]) "A point.")
(contract g [] str "Pops and puts.")
(defn g []
  (var ps [(Point :x 1 :y 2) (Point :x 3 :y 4)])
  (def last (pop! ps))
  (push! ps (Point :x 5 :y 6))
  (put! ps 0 (Point :x 7 :y 8))
  (var people [(Person :name "p" :tags ["t"])])
  (def who (pop! people))
  (def none (pop! people))
  (println (show last)) (println (show who)) (println (show none))
  (show ps))
(println (g))"#;
    assert_eq!(
        printed(source),
        [
            r#"[(Person :name "A" :tags ["x"]) (Person :name "b" :tags ["y" "z"])]"#,
            r#"(Some (Point :x 3 :y 4))"#,
            r#"(Some (Person :name "p" :tags ["t"]))"#,
            r#"None"#,
            r#"[(Point :x 7 :y 8) (Point :x 5 :y 6)]"#
        ]
    );
}

#[test]
fn closures_keep_what_they_capture_in_place_as_before() {
    let source = r#"@(derive Equal Copy) (contract Point (struct [x:i64 y:i64]) "A point.")
(contract Person (struct [name:str age:i64]) "Held.")
(contract adder [Point] (fn [Point] Point) "Adds p.")
(defn adder [p] (fn [q] (Point :x (+ (get p :x) (get q :x)) :y (+ (get p :y) (get q :y)))))
(contract greeter [own Person i64] (fn [i64] str) "Greets.")
(defn greeter [who n] (fn [k] (show [(get who :age) n k])))
(contract both [Point own Option<Point> i64] (fn [] str) "Captures three.")
(defn both [p o n] (fn [] (show [(show p) (show o) (show n)])))
(contract run [] str "Uses the closures.")
(defn run []
  (def add (adder (Point :x 1 :y 2)))
  (println (show (add (Point :x 10 :y 20))))
  (def greet (greeter (Person :name "a" :age 30) 7))
  (println (greet 1))
  (def b (both (Point :x 3 :y 4) (Some (Point :x 5 :y 6)) 9))
  (println (b))
  (var total (Point :x 0 :y 0))
  (for [i 0 3] (set! total (add total)))
  (show total))
(println (run))"#;
    assert_eq!(
        printed(source),
        [
            r#"(Point :x 11 :y 22)"#,
            r#"[30 7 1]"#,
            r#"["(Point :x 3 :y 4)" "(Some (Point :x 5 :y 6))" "9"]"#,
            r#"(Point :x 3 :y 6)"#
        ]
    );
}

#[test]
fn top_level_structs_are_set_cleared_and_dropped_as_before() {
    let ran = crate::support::run_steps(&[
        r#"(contract Tag (struct [n:i64]) "T.")"#,
        r#"(impl Drop Tag (defn drop! [t] (println (show (get t :n)))))"#,
        r#"(contract P (struct [a:i64 t:Tag]) "P.")"#,
        r#"(var p (P :a 1 :t (Tag :n 5)))"#,
        r#"(get p :a)"#,
        r#"(clear p)"#,
        r#"(var p 7)"#,
        r#"p"#,
        r#"(contract Q (struct [x:i64 y:i64 z:i64]) "Q.")"#,
        r#"(def q (Q :x 1 :y 2 :z 3))"#,
        r#"(def after 9)"#,
        r#"(show [(get q :z) after])"#,
        r#"(clear q)"#,
        r#"(def q (Q :x 4 :y 5 :z 6))"#,
        r#"(show [(get q :y) after])"#,
    ]);
    let got: Vec<(Outcome, String)> = ran
        .iter()
        .map(|run| (run.outcome, run.text.replace('\n', " / ")))
        .collect();
    let want = [
        (Outcome::Ran, r#"(contract Tag (struct [n:i64]))"#),
        (Outcome::Ran, r#"(impl Drop Tag)"#),
        (Outcome::Ran, r#"(contract P (struct [a:i64 t:Tag]))"#),
        (Outcome::Ran, r#"p:P"#),
        (Outcome::Ran, r#"1:i64"#),
        (Outcome::Ran, r#"5"#),
        (Outcome::Ran, r#"p:i64"#),
        (Outcome::Ran, r#"7:i64"#),
        (Outcome::Ran, r#"(contract Q (struct [x:i64 y:i64 z:i64]))"#),
        (Outcome::Ran, r#"q:Q"#),
        (Outcome::Ran, r#"after:i64"#),
        (Outcome::Ran, r#""[3 9]":str"#),
        (Outcome::Ran, r#""#),
        (Outcome::Ran, r#"q:Q"#),
        (Outcome::Ran, r#""[5 9]":str"#),
    ];
    let want: Vec<(Outcome, String)> = want.iter().map(|(o, t)| (*o, t.to_string())).collect();
    assert_eq!(got, want);
}

#[test]
fn top_level_structs_are_kept_as_their_fields_as_before() {
    let source = r#"@(derive Equal Copy) (contract Point (struct [x:i64 y:i64]) "A point.")
(contract Tag (struct [n:i64]) "Says when it goes.")
(impl Drop Tag (defn drop! [t] (println (show [-1 (get t :n)]))))
(contract Held (struct [name:str at:Point tag:Tag]) "Holds a tag.")
(contract bump! [mut Point] nil "Changes p.")
(defn bump! [p] (put! p :x (+ (get p :x) 100)) nil)
(contract x-of! [mut Point] Ref<mut i64> "x.")
(defn x-of! [p] (get p :x))
(contract origin Point "The origin.")
@static
(def origin (Point :x 0 :y 0))
@static
(def unit (Point :x 1 :y 2))
(var gp (Point :x 1 :y 2))
(contract read [] i64 "Reads globals.")
(defn read [] (+ (get origin :x) (get unit :x)))
(println (show [(read) (get gp :y)]))
(set! gp (Point :x 5 :y 6))
(put! gp :y 60)
(bump! gp)
(println (show gp))
(do (def r (x-of! gp)) (set! r 7))
(println (show gp))
(def old (replace! gp (Point :x 8 :y 9)))
(println (show [old gp])) (println (show (== old gp)))
(var maybe (Some (Point :x 3 :y 3)))
(set! maybe None)
(println (show maybe))
(set! maybe (Some (Point :x 4 :y 4)))
(println (show maybe))
(var t (Tag :n 1))
(set! t (Tag :n 2))
(var h (Held :name "h" :at (Point :x 1 :y 1) :tag (Tag :n 3)))
(set! h (Held :name "i" :at (Point :x 2 :y 2) :tag (Tag :n 4)))
(println (show (get h :at)))
@static
(def kept (Point :x 8 :y 9))
(contract moved [] Point "Copies a global.")
(defn moved [] kept)
(println (show (moved)))
(def d (dread (fn [] (do (yield) (get kept :x)))))
(resume d)
(println (show (resume d)))
(println "end")"#;
    assert_eq!(
        printed(source),
        [
            r#"[1 2]"#,
            r#"(Point :x 105 :y 60)"#,
            r#"(Point :x 7 :y 60)"#,
            r#"[(Point :x 7 :y 60) (Point :x 8 :y 9)]"#,
            r#"false"#,
            r#"None"#,
            r#"(Some (Point :x 4 :y 4))"#,
            r#"[-1 1]"#,
            r#"[-1 3]"#,
            r#"(Point :x 2 :y 2)"#,
            r#"(Point :x 8 :y 9)"#,
            r#"(Some 8)"#,
            r#"end"#
        ]
    );
}

#[test]
fn each_and_next_give_items_of_structs_where_they_are_as_before() {
    let source = r#"(contract Point (struct [x:i64 y:i64]) "A point.")
(contract Person (struct [name:str tags:Vector<str>]) "Held.")
(contract walk [] nil "Goes over vectors.")
(defn walk []
  (def ps [(Point :x 1 :y 2) (Point :x 3 :y 4)])
  (each [p ps] (println (show p)))
  (def people [(Person :name "a" :tags ["x"]) (Person :name "b" :tags [])])
  (each [who people] (println (show who)))
  (def maybes [(Some (Point :x 5 :y 6)) None])
  (each [m maybes] (println (show m)))
  (def none:Vector<Point> [])
  (each [p none] (println (show p)))
  (each [c "hé"] (println (show c)))
  (var it (iter ps))
  (println (show (next! it)))
  (println (show (next! it)))
  (println (show (next! it)))
  nil)
(walk)"#;
    assert_eq!(
        printed(source),
        [
            r#"(Point :x 1 :y 2)"#,
            r#"(Point :x 3 :y 4)"#,
            r#"(Person :name "a" :tags ["x"])"#,
            r#"(Person :name "b" :tags [])"#,
            r#"(Some (Point :x 5 :y 6))"#,
            r#"None"#,
            r#"h"#,
            r#"é"#,
            r#"(Some (Point :x 1 :y 2))"#,
            r#"(Some (Point :x 3 :y 4))"#,
            r#"None"#
        ]
    );
}

#[test]
fn equal_through_impls_reads_structs_where_they_are_as_before() {
    let source = r#"(contract Point (struct [x:i64 y:i64]) "A point.")
(impl Equal Point (defn == [a b] (== (get a :x) (get b :x))))
@(derive Equal) (contract Pair (struct [p:Point n:i64]) "Derived, a hook inside.")
@(derive Equal) (contract Kind (variant (One Point) (Two Point Point) Zero) "Cases.")
(contract check [] nil "Compares through hooks.")
(defn check []
  (def p (Pair :p (Point :x 1 :y 0) :n 1))
  (def q (Pair :p (Point :x 1 :y 9) :n 1))
  (def r (Pair :p (Point :x 2 :y 0) :n 1))
  (println (show [(== p q) (== p r)]))
  (def a (Some (Point :x 1 :y 2)))
  (def b (Some (Point :x 1 :y 3)))
  (def c:Option<Point> None)
  (println (show [(== a b) (== a c) (== c c)]))
  (def k (Kind/Two (Point :x 1 :y 0) (Point :x 2 :y 0)))
  (def m (Kind/Two (Point :x 1 :y 5) (Point :x 2 :y 5)))
  (def z Kind/Zero)
  (println (show [(== k m) (== k z) (== z Kind/Zero)]))
  (def o:Result<Point str> (Ok (Point :x 4 :y 0)))
  (def e:Result<Point str> (Err "no"))
  (println (show [(== o o) (== o e) (== e e)]))
  nil)
(check)"#;
    assert_eq!(
        printed(source),
        [
            r#"[true false]"#,
            r#"[true false true]"#,
            r#"[true false true]"#,
            r#"[true false true]"#
        ]
    );
}

#[test]
fn types_that_hold_themselves_are_boxed_as_in_rust_as_before() {
    let source = r#"@(derive Equal Hash) (contract Cell (struct [value:i64 next:Option<Cell>]) "A list cell.")
@(derive Equal Hash) (contract Tree (variant Leaf (Node Tree i64 Tree)) "A tree.")
@(derive Equal) (contract Ints (variant Nil (Cons i64 Ints)) "A list.")
(contract sum [Tree] i64 "Adds a tree.")
(defn sum [t] (match t Tree/Leaf 0 (Tree/Node l v r) (+ (sum l) (+ v (sum r)))))
(contract count [Ints] i64 "Length.")
(defn count [l] (match l Ints/Nil 0 (Ints/Cons _ rest) (+ 1 (count rest))))
(contract run [] nil "Self-holding values.")
(defn run []
  (def c (Cell :value 1 :next (Some (Cell :value 2 :next None))))
  (println (show c))
  (def d (Cell :value 1 :next (Some (Cell :value 2 :next None))))
  (println (show [(== c d) (== (hash c) (hash d))]))
  (match (get c :next) (Some n) (println (show (get n :value))) None (println "none"))
  (var cells [c (Cell :value 3 :next None)])
  (println (show (pop! cells)))
  (println (show (get cells 0)))
  (println (show (get cells 5)))
  (each [x cells] (println (show x)))
  (def t (Tree/Node (Tree/Node Tree/Leaf 1 Tree/Leaf) 2 (Tree/Node Tree/Leaf 3 Tree/Leaf)))
  (println (show t))
  (println (show (sum t)))
  (def u (Tree/Node (Tree/Node Tree/Leaf 1 Tree/Leaf) 2 (Tree/Node Tree/Leaf 3 Tree/Leaf)))
  (println (show [(== t u) (== (hash t) (hash u)) (== t Tree/Leaf)]))
  (def l (Ints/Cons 1 (Ints/Cons 2 Ints/Nil)))
  (println (show l)) (println (show (count l)))
  (var maybe:Option<Cell> None)
  (set! maybe (Some (Cell :value 9 :next None)))
  (println (show maybe))
  nil)
(run)"#;
    assert_eq!(
        printed(source),
        [
            r#"(Cell :value 1 :next (Some (Cell :value 2 :next None)))"#,
            r#"[true true]"#,
            r#"2"#,
            r#"(Some (Cell :value 3 :next None))"#,
            r#"(Some (Cell :value 1 :next (Some (Cell :value 2 :next None))))"#,
            r#"None"#,
            r#"(Cell :value 1 :next (Some (Cell :value 2 :next None)))"#,
            r#"(Tree/Node (Tree/Node Tree/Leaf 1 Tree/Leaf) 2 (Tree/Node Tree/Leaf 3 Tree/Leaf))"#,
            r#"6"#,
            r#"[true true false]"#,
            r#"(Ints/Cons 1 (Ints/Cons 2 Ints/Nil))"#,
            r#"2"#,
            r#"(Some (Cell :value 9 :next None))"#
        ]
    );
}

#[test]
fn channels_carry_structs_as_their_values_as_before() {
    let source = r#"(contract Point (struct [x:i64 y:i64]) "A point.")
(contract Person (struct [name:str tags:Vector<str>]) "Held.")
(contract run [] nil "Sends structs.")
(defn run []
  (def ch:Chan<Point> (chan 2))
  (send! ch (Point :x 1 :y 2))
  (send! ch (Point :x 3 :y 4))
  (println (show (take! ch)))
  (def tx (clone ch))
  (weave (fn [] (do (send! tx (Point :x 5 :y 6)) (send! tx (Point :x 7 :y 8)) (close! tx))))
  (each [p ch] (println (show p)))
  (def people:Chan<Person> (chan 1))
  (send! people (Person :name "a" :tags ["t"]))
  (println (show (take! people)))
  (def maybe:Chan<Option<Point>> (chan 2))
  (send! maybe (Some (Point :x 9 :y 9)))
  (send! maybe None)
  (println (show (take! maybe)))
  (println (show (take! maybe)))
  (def out:Chan<Point> (chan 1))
  (def in:Chan<Point> (chan 1))
  (send! in (Point :x 10 :y 11))
  (select [p (take! in)] (println (show p)) _ (println "nothing"))
  (select (send! out (Point :x 12 :y 13)) (println "sent") _ (println "full"))
  (select (send! out (Point :x 14 :y 15)) (println "sent") _ (println "full"))
  (println (show (take! out)))
  (close! out)
  (var it out)
  (println (show (next! it)))
  nil)
(run)"#;
    assert_eq!(
        printed(source),
        [
            r#"(Point :x 1 :y 2)"#,
            r#"(Point :x 3 :y 4)"#,
            r#"(Point :x 5 :y 6)"#,
            r#"(Point :x 7 :y 8)"#,
            r#"(Person :name "a" :tags ["t"])"#,
            r#"(Some (Point :x 9 :y 9))"#,
            r#"None"#,
            r#"(Point :x 10 :y 11)"#,
            r#"sent"#,
            r#"full"#,
            r#"(Point :x 12 :y 13)"#,
            r#"None"#
        ]
    );
}

#[test]
fn dreads_give_back_structs_as_their_values_as_before() {
    let source = r#"(contract Point (struct [x:i64 y:i64]) "A point.")
(contract Wrap (struct [inner:str]) "One field.")
(contract Cell (struct [value:i64 next:Option<Cell>]) "A list cell.")
(def d (dread (fn [] (do (yield) (Point :x 8 :y 9)))))
(println (show (resume d)))
(println (show (resume d)))
(def e (dread (fn [] (Wrap :inner "w"))))
(println (show (resume e)))
(def f (dread (fn [] (Cell :value 1 :next (Some (Cell :value 2 :next None))))))
(println (show (resume f)))
(def g (dread (fn [] (Some (Cell :value 3 :next None)))))
(println (show (resume g)))
(weave (fn [] (Point :x 1 :y 1)))
(def w (Wrap :inner "top"))
(println (show w))
(def p (Point :x 4 :y 5))
(println (show p))
(def c (Cell :value 6 :next None))
(println (show c))
(contract h [] Point "In a function.")
(defn h [] (do (def q (dread (fn [] (Point :x 10 :y 11)))) (match (resume q) (Some r) r None (Point :x 0 :y 0))))
(println (show (h)))"#;
    assert_eq!(
        printed(source),
        [
            r#"None"#,
            r#"(Some (Point :x 8 :y 9))"#,
            r#"(Some (Wrap :inner "w"))"#,
            r#"(Some (Cell :value 1 :next (Some (Cell :value 2 :next None))))"#,
            r#"(Some (Some (Cell :value 3 :next None)))"#,
            r#"(Wrap :inner "top")"#,
            r#"(Point :x 4 :y 5)"#,
            r#"(Cell :value 6 :next None)"#,
            r#"(Point :x 10 :y 11)"#
        ]
    );
}

#[test]
fn show_repr_and_hash_through_impls_read_structs_where_they_are_as_before() {
    let source = r#"(contract Point (struct [x:i64 y:i64]) "A point.")
(impl Show Point (defn show [p] (show [(get p :x) (get p :y)])))
(impl Repr Point (defn repr [p] (show [-1 (get p :x)])))
(impl Hash Point (defn hash [p] (hash (get p :x))))
(impl Equal Point (defn == [a b] (== (get a :x) (get b :x))))
@(derive Hash Equal) (contract Pair (struct [p:Point n:i64 tag:str]) "Derived, impls inside.")
@(derive Hash Equal) (contract Kind (variant (One Point) (Two Point Point) Zero) "Cases.")
(contract run [] nil "Shows and hashes through impls.")
(defn run []
  (def a (Pair :p (Point :x 1 :y 2) :n 3 :tag "t"))
  (def b (Pair :p (Point :x 1 :y 9) :n 3 :tag "t"))
  (println (show a))
  (println (repr a))
  (println (show [(== (hash a) (hash b)) (== a b)]))
  (def o (Some (Point :x 4 :y 5)))
  (println (show o))
  (println (repr o))
  (def k (Kind/Two (Point :x 6 :y 7) (Point :x 8 :y 9)))
  (def m (Kind/Two (Point :x 6 :y 0) (Point :x 8 :y 0)))
  (println (show k))
  (println (repr k))
  (println (show [(== (hash k) (hash m)) (== (hash k) (hash Kind/Zero))]))
  (def r:Result<Point str> (Ok (Point :x 1 :y 1)))
  (println (show r))
  (println (repr (Point :x 3 :y 3)))
  nil)
(run)"#;
    assert_eq!(
        printed(source),
        [
            r#"(Pair :p [-1 1] :n 3 :tag "t")"#,
            r#"(Pair :p [-1 1] :n 3 :tag "t")"#,
            r#"[true true]"#,
            r#"(Some [-1 4])"#,
            r#"(Some [-1 4])"#,
            r#"(Kind/Two [-1 6] [-1 8])"#,
            r#"(Kind/Two [-1 6] [-1 8])"#,
            r#"[true false]"#,
            r#"(Ok [-1 1])"#,
            r#"[-1 3]"#
        ]
    );
}

#[test]
fn c_calls_take_and_give_structs_as_their_values_as_before() {
    let source = r#"@(extern "C" :size 16)
(contract Timespec (struct [sec:i64 nsec:i64]) "C's struct timespec.")
@(extern "C" "" "clock_gettime")
(contract clock-gettime! [i32 mut Timespec] i32 "Now.")
@(extern "C" :size 8)
(contract DivT (struct [quot:i32 rem:i32]) "C's div_t.")
@(extern "C" "" "div")
(contract c-div [i32 i32] DivT "Divides.")
@(extern "C" :blocking "" "div")
(contract slow-div [i32 i32] DivT "Divides on a thread.")
@(extern "C" :size 16)
(contract Outer (struct [d:DivT t:i64]) "Nested.")
(var gt (Timespec :sec 0 :nsec 0))
(clock-gettime! 0 gt)
(println (show (< 0 (get gt :sec))))
(println (show (c-div 17 5)))
(println (show (slow-div 23 4)))
(def r (c-div 9 2))
(println (show [(get r :quot) (get r :rem)]))
(def o (Outer :d (DivT :quot 1 :rem 2) :t 3))
(def ob (unwrap (Bytes o)))
(println (show (len ob)))
(println (show (Outer ob)))
(println (show (Outer (unwrap (Bytes (DivT :quot 5 :rem 6))))))
(contract inside [] str "In a function.")
(defn inside [] (var t (Timespec :sec 0 :nsec 0)) (clock-gettime! 0 t) (def q (slow-div 7 2)) (show [(< 0 (get t :sec)) (== 1 (get q :rem))]))
(println (inside))"#;
    assert_eq!(
        printed(source),
        [
            r#"true"#,
            r#"(DivT :quot 3 :rem 2)"#,
            r#"(DivT :quot 5 :rem 3)"#,
            r#"[4 1]"#,
            r#"16"#,
            r#"(Ok (Outer :d (DivT :quot 1 :rem 2) :t 3))"#,
            r#"(Err "8 bytes, not the 16 a Outer takes")"#,
            r#"[true true]"#
        ]
    );
}

#[test]
fn vectors_of_structs_through_impls_read_items_where_they_are_as_before() {
    let source = r#"(contract Point (struct [x:i64 y:i64]) "A point.")
(impl Show Point (defn show [p] (show [(get p :x)])))
(impl Hash Point (defn hash [p] (hash (get p :x))))
(impl Equal Point (defn == [a b] (== (get a :x) (get b :x))))
@(derive Hash Equal) (contract Pair (struct [p:Point n:i64]) "Impls inside.")
(contract run [] nil "Vectors through impls.")
(defn run []
  (def v [(Point :x 1 :y 2) (Point :x 3 :y 4)])
  (def w [(Point :x 1 :y 9) (Point :x 3 :y 9)])
  (def u [(Point :x 1 :y 9)])
  (println (show v))
  (println (repr v))
  (println (show [(== v w) (== v u) (== (hash v) (hash w))]))
  (def ps [(Pair :p (Point :x 5 :y 0) :n 1)])
  (def qs [(Pair :p (Point :x 5 :y 7) :n 1)])
  (println (show ps))
  (println (show [(== ps qs) (== (hash ps) (hash qs))]))
  (var s (Point :x 0 :y 0))
  (def old (replace! s (Point :x 8 :y 8)))
  (println (show [old s]))
  nil)
(run)"#;
    assert_eq!(
        printed(source),
        [
            r#"[(Point :x 1 :y 2) (Point :x 3 :y 4)]"#,
            r#"[(Point :x 1 :y 2) (Point :x 3 :y 4)]"#,
            r#"[true false true]"#,
            r#"[(Pair :p (Point :x 5 :y 0) :n 1)]"#,
            r#"[true true]"#,
            r#"[(Point :x 0 :y 0) (Point :x 8 :y 8)]"#
        ]
    );
}

#[test]
fn the_repl_shows_and_drops_structs_where_they_are_as_before() {
    let ran = crate::support::run_steps(&[
        r#"(contract Point (struct [x:i64 y:i64]) "P.")"#,
        r#"(Point :x 1 :y 2)"#,
        r#"(contract Tag (struct [n:i64]) "T.")"#,
        r#"(impl Drop Tag (defn drop! [t] (println (show (get t :n)))))"#,
        r#"(Tag :n 7)"#,
        r#"(contract Q (struct [p:Point s:str]) "Q.")"#,
        r#"(impl Repr Point (defn repr [p] (show [-1 (get p :x)])))"#,
        r#"(Q :p (Point :x 3 :y 4) :s "q")"#,
        r#"(Point :x 5 :y 6)"#,
        r#"(Some (Point :x 8 :y 9))"#,
        r#"(def p (Point :x 1 :y 1))"#,
        r#"p"#,
    ]);
    let got: Vec<(Outcome, String)> = ran
        .iter()
        .map(|run| (run.outcome, run.text.replace('\n', " / ")))
        .collect();
    let want = [
        (Outcome::Ran, r#"(contract Point (struct [x:i64 y:i64]))"#),
        (Outcome::Ran, r#"(Point :x 1 :y 2):Point"#),
        (Outcome::Ran, r#"(contract Tag (struct [n:i64]))"#),
        (Outcome::Ran, r#"(impl Drop Tag)"#),
        (Outcome::Ran, r#"(Tag :n 7):Tag / 7"#),
        (Outcome::Ran, r#"(contract Q (struct [p:Point s:str]))"#),
        (Outcome::Ran, r#"(impl Repr Point)"#),
        (Outcome::Ran, r#"(Q :p [-1 3] :s "q"):Q"#),
        (Outcome::Ran, r#"[-1 5]:Point"#),
        (Outcome::Ran, r#"(Some [-1 8]):Option<Point>"#),
        (Outcome::Ran, r#"p:Point"#),
        (Outcome::Ran, r#"[-1 1]:Point"#),
    ];
    let want: Vec<(Outcome, String)> = want.iter().map(|(o, t)| (*o, t.to_string())).collect();
    assert_eq!(got, want);
}
