//! Modules: a file is a module, its exports are reached through `import`
//! and `use`, and each runs once.

use std::path::{Path, PathBuf};

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::{Colour, Kind};
use aba_driver::session::{Event, Outcome, with_big_stack};

/// A fresh folder holding `files`, each a path and its text.
fn folder(test: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aba-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    for (path, text) in files {
        let file = dir.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    dir
}

struct FileRun {
    outcome: Outcome,
    printed: Vec<String>,
    failure: Option<(Kind, String)>,
}

/// Runs the folder's `main.aba` in a session of its own.
fn run_main(dir: &Path) -> FileRun {
    let path = dir.join("main.aba");
    with_big_stack(move || {
        let mut session = crate::support::session();
        let mut events = Vec::new();
        let outcome = session.run_file(&path, &mut |event| events.push(event));
        let mut run = FileRun {
            outcome,
            printed: crate::support::printed_lines(&events),
            failure: None,
        };
        for event in &events {
            if let Event::Failure(error) = event {
                let text = session.render(event, Colour::Off);
                run.failure = Some((error.kind, text));
            }
        }
        run
    })
}

fn printed(test: &str, files: &[(&str, &str)]) -> Vec<String> {
    let run = run_main(&folder(test, files));
    assert_eq!(run.outcome, Outcome::Ran, "{:?}", run.failure);
    run.printed
}

fn failure(test: &str, files: &[(&str, &str)]) -> (Kind, String) {
    let run = run_main(&folder(test, files));
    assert_eq!(run.outcome, Outcome::Failed);
    run.failure.expect("a failure event")
}

const QUEUE: &str = r#"(use aba/def) (contract start [] Vector<i64> "Not shared.")
(def start (fn [] [7]))
@public
(contract new [] Vector<i64> "A queue.")
(def new (fn [] (start)))
"#;

#[test]
fn import_reaches_exports_through_a_prefix() {
    let main = "(import queue)\n(println (show (queue/new)))";
    let short = "(import queue :as q)\n(println (show (q/new)))";
    let open = "(use queue)\n(println (show (new)))";
    for (test, source) in [("prefix", main), ("short", short), ("open", open)] {
        let files = [("queue.aba", QUEUE), ("main.aba", source)];
        assert_eq!(printed(test, &files), ["[7]"], "{source}");
    }
}

#[test]
fn custom_annotations_follow_module_visibility_and_qualification() {
    let a = r#"
@public (defannotation traits :on [struct-contract] [trait] `[(derive ,trait)])
(defannotation hidden :on [struct-contract] [] `[(derive Copy)])
@hidden (contract Hidden (struct [x:i64]))
"#;
    let b = "@public (defannotation traits :on [struct-contract] [] `[(derive Copy)])";
    let usable = r#"(import a :as lib)
@(lib/traits Equal) (contract Number (struct [n:i64]))
(println (show (== (Number :n 1) (Number :n 1))))"#;
    assert_eq!(
        printed("public-annotation", &[("a.aba", a), ("main.aba", usable)]),
        ["true"]
    );

    let (_, message) = failure(
        "private-annotation",
        &[
            ("a.aba", a),
            (
                "main.aba",
                "(import a) @a/hidden (contract Number (struct [n:i64]))",
            ),
        ],
    );
    assert!(
        message.contains("annotation `a/hidden` is private"),
        "{message}"
    );

    let (_, message) = failure(
        "ambiguous-annotation",
        &[
            ("a.aba", a),
            ("b.aba", b),
            (
                "main.aba",
                "(use a) (use b) @traits (contract Number (struct [n:i64]))",
            ),
        ],
    );
    assert!(message.contains("ambiguous"), "{message}");

    let mut duplicate = usable.replace(
        "@(lib/traits Equal)",
        "@[(derive Equal) (lib/traits Equal)]",
    );
    duplicate.push('\n');
    let (_, message) = failure(
        "annotation-template-location",
        &[("a.aba", a), ("main.aba", &duplicate)],
    );
    assert!(message.contains("duplicate derive annotation"), "{message}");
    assert!(
        message.contains("macro template at") && message.contains("a.aba:2:"),
        "{message}"
    );
}

#[test]
fn a_path_reads_from_folders_and_the_last_part_is_the_prefix() {
    let files = [
        ("lib/queue.aba", QUEUE),
        (
            "main.aba",
            "(import lib/queue)\n(println (show (queue/new)))",
        ),
    ];
    assert_eq!(printed("folders", &files), ["[7]"]);
}

#[test]
fn a_name_without_export_stays_in_its_module() {
    let (kind, text) = failure(
        "private",
        &[("queue.aba", QUEUE), ("main.aba", "(use queue)\n(start)")],
    );
    assert_eq!(kind, Kind::Error(Code::UnknownName));
    assert!(text.contains("`queue/start` is private"), "{text}");
}

#[test]
fn a_misspelt_name_is_told_of_what_a_module_exports_not_what_it_keeps() {
    // as rustc suggests only an item the code can reach
    let cases = [
        ("open-export", "(use queue)\n(nw)", Some("`new`")),
        (
            "prefix-export",
            "(import queue)\n(queue/nw)",
            Some("`queue/new`"),
        ),
        ("open-private", "(use queue)\n(strat)", None),
    ];
    for (test, main, suggested) in cases {
        let (kind, text) = failure(test, &[("queue.aba", QUEUE), ("main.aba", main)]);
        assert_eq!(kind, Kind::Error(Code::UnknownName), "{main}\n{text}");
        match suggested {
            Some(name) => assert!(text.contains(name), "{main}\n{text}"),
            None => assert!(!text.contains("`start`"), "{main}\n{text}"),
        }
    }
}

#[test]
fn a_name_written_by_its_full_path_is_told_how_to_write_it() {
    // another module's name is reached through a use or an import, never
    // by its path; only a name it keeps is private
    let cases = [
        ("full-open", "(use queue)\n(queue/new)", "write it as `new`"),
        (
            "full-short",
            "(import queue :as q)\n(queue/new)",
            "write it as `q/new`",
        ),
        (
            "full-private",
            "(use queue)\n(queue/start)",
            "`queue/start` is private",
        ),
    ];
    for (test, main, help) in cases {
        let (kind, text) = failure(test, &[("queue.aba", QUEUE), ("main.aba", main)]);
        assert_eq!(kind, Kind::Error(Code::UnknownName), "{main}\n{text}");
        assert!(text.contains(help), "{main}\n{text}");
    }
    // queue is loaded, but by another module: main brought it in neither way
    let other = "(use queue)";
    let files = [
        ("queue.aba", QUEUE),
        ("other.aba", other),
        ("main.aba", "(use other)\n(queue/new)"),
    ];
    let (kind, text) = failure("full-unused", &files);
    assert_eq!(kind, Kind::Error(Code::UnknownName), "{text}");
    assert!(
        text.contains("write (use queue) first, then `new`"),
        "{text}"
    );
}

#[test]
fn an_unknown_name_with_a_slash_is_not_told_to_def_it() {
    // def refuses a name with / in it; as rustc says "cannot find `x` in
    // module" or "undeclared module", the help names the prefix
    let cases = [
        (
            "slash-import",
            "(import queue)\n(queue/zzzzzz)",
            "`queue` exports no name `zzzzzz`",
        ),
        (
            "slash-nothing",
            "(nope/zzzzzz)",
            "nothing is imported as `nope`",
        ),
    ];
    for (test, main, help) in cases {
        let (kind, text) = failure(test, &[("queue.aba", QUEUE), ("main.aba", main)]);
        assert_eq!(kind, Kind::Error(Code::UnknownName), "{main}\n{text}");
        assert!(text.contains(help), "{main}\n{text}");
        assert!(!text.contains("(def "), "{main}\n{text}");
    }
}

#[test]
fn types_traits_and_impls_cross_modules() {
    let shapes = r#"(use aba/def) @public
(contract Point (struct [x:f64 y:f64]) "A point.")
@public
(contract Direction (enum [North South]) "A way.")
@public
(trait Area "Has an area." (contract area [Self] f64 "Its area."))
(impl Area Point (def area (fn [p] (* (get p :x) (get p :y)))))
"#;
    let main = r#"(import shapes)
(println (show (shapes/area (shapes/Point :x 2.0 :y 3.0))))
(println (show (== shapes/Direction/South shapes/Direction/South)))
(contract Square (struct [side:f64]) "A square.")
(impl shapes/Area Square (def area (fn [s] (get s :side))))
(println (show (shapes/area (Square :side 4.0))))"#;
    let files = [("shapes.aba", shapes), ("main.aba", main)];
    assert_eq!(printed("types", &files), ["6.0", "true", "4.0"]);
}

#[test]
fn a_module_runs_once_however_often_it_is_imported() {
    let files = [
        ("noisy.aba", "(use aba/io) (println \"loaded\")"),
        ("other.aba", "(import noisy)"),
        (
            "main.aba",
            "(import noisy)\n(import other)\n(import noisy :as n)",
        ),
    ];
    assert_eq!(printed("once", &files), ["loaded"]);
}

#[test]
fn import_failures_are_errors_with_the_file_named() {
    let (kind, _) = failure(
        "circle",
        &[
            ("a.aba", "(import b)"),
            ("b.aba", "(import a)"),
            ("main.aba", "(import a)"),
        ],
    );
    assert_eq!(kind, Kind::Error(Code::BadForm));
    let (kind, _) = failure("missing", &[("main.aba", "(import nowhere)")]);
    assert_eq!(kind, Kind::Error(Code::UnknownName));
    let (kind, text) = failure(
        "broken",
        &[
            ("bad.aba", "(def a 1)\n(+ a \"x\")"),
            ("main.aba", "(import bad)"),
        ],
    );
    assert_eq!(kind, Kind::Error(Code::WrongArgumentType));
    assert!(text.contains("bad.aba:2:"), "{text}");
    let (kind, _) = failure("slash", &[("main.aba", "(def a/b 1)")]);
    assert_eq!(kind, Kind::Error(Code::BadForm));
}

#[test]
fn a_module_that_failed_can_be_imported_again_once_fixed() {
    let dir = folder(
        "retry",
        &[
            (
                "half.aba",
                "@public\n(contract one i64 \"One.\")\n(def one 1)\n(defmacro stale [] `7)\n(+ one \"x\")",
            ),
            ("main.aba", "(import half)"),
            ("again.aba", "(import half)\n(println (show half/one))"),
        ],
    );
    let main = dir.join("main.aba");
    let again = dir.join("again.aba");
    let fix = dir.clone();
    let runs = with_big_stack(move || {
        let mut session = crate::support::session();
        let first = session.run_file(&main, &mut |_| {});
        std::fs::write(
            fix.join("half.aba"),
            "@public\n(contract one i64 \"One.\")\n(def one 1)",
        )
        .unwrap();
        let mut printed = Vec::new();
        let second = session.run_file(&again, &mut |event| {
            printed.push(event);
        });
        let stale_macro = session.run("(half/stale)", &mut |_| {});
        (
            first,
            second,
            crate::support::printed_lines(&printed),
            stale_macro,
        )
    });
    assert_eq!(
        runs,
        (
            Outcome::Failed,
            Outcome::Ran,
            vec!["1".to_string()],
            Outcome::Failed
        )
    );
}

#[test]
fn an_import_path_stays_inside_the_importing_folder() {
    let cases = [
        "(import ../secret)",
        "(import lib/../../secret)",
        "(use ../secret)",
        "(import /etc/secret)",
        "(import ./secret)",
    ];
    for source in cases {
        let (kind, text) = failure("inside", &[("main.aba", source)]);
        assert_eq!(kind, Kind::Error(Code::BadForm), "{source}: {text}");
        assert!(text.contains("leaves the folder"), "{source}: {text}");
    }
}

const AT: &str = r#"(use aba/def) (use aba/io) (contract at! [mut Vector<i64> usize] Ref<mut i64> "Item i, to change.")
(def at! (fn [v i] (get v i)))
(var v [1 2 3])
(def r (at! v 0))
"#;

// A module's top-level names are stored with its path in front, and a
// borrow of one is kept under that name, so the rules hold inside a module
// as they do in a file run on its own.
#[test]
fn a_borrow_of_a_modules_name_locks_it_as_it_does_at_the_top_level() {
    // each borrow is used after, so it is still alive
    let cases = [
        // changing what a borrow points into
        ("changed", "(push! v 4)\n(println (show r))"),
        // reading it while the borrow may change it
        ("read", "(println (show v))\n(println (show r))"),
        // the borrow handed on to another name is still a borrow
        ("handed-on", "(def s r)\n(push! v 4)\n(println (show s))"),
    ];
    for (name, use_) in cases {
        let module = format!("{AT}{use_}\n");
        let files = [("main.aba", "(import m)"), ("m.aba", module.as_str())];
        let (kind, text) = failure(&format!("module-borrow-{name}"), &files);
        assert_eq!(kind, Kind::Error(Code::BorrowConflict), "{use_}\n{text}");
    }
}

// A borrow of one module's name says nothing about another module's name
// that is spelled the same.
#[test]
fn a_borrow_in_one_module_does_not_lock_a_namesake_in_another() {
    let main = "(import m)\n(var v [1])\n(push! v 2)\n(println (show v))";
    let files = [("main.aba", main), ("m.aba", AT)];
    assert_eq!(printed("module-borrow-namesake", &files), ["[1 2]"]);
}

/// A module exporting `join`, a type `Pair` and a macro `twice`, each
/// giving `tag`, so two of them share every name.
fn shared_names(tag: &str) -> String {
    format!(
        r#"(use aba/def)
@public
(contract join [str str] str "Joins two texts.")
(def join (fn [a b] "{tag}"))
@public
(contract Pair (struct [left:i64]) "A pair.")
(defmacro twice [x] `(do ,x "{tag}"))
@public
(contract only-{tag} [] str "A name no other module has.")
(def only-{tag} (fn [] "{tag}"))
"#
    )
}

// Two `use`d modules that export the same name: the name stands for
// neither, as Rust's glob imports do, so using it is an error that says
// to import them instead. Nothing picks the first one quietly.
#[test]
fn a_name_two_used_modules_export_is_ambiguous() {
    let (one, two) = (shared_names("one"), shared_names("two"));
    let uses = [
        ("function", "(join \"a\" \"b\")"),
        ("type", "(Pair :left 1)"),
        ("macro", "(twice 1)"),
    ];
    for (what, used) in uses {
        let main = format!("(use one)\n(use two)\n{used}");
        let files = [
            ("one.aba", one.as_str()),
            ("two.aba", two.as_str()),
            ("main.aba", main.as_str()),
        ];
        let (kind, text) = failure(&format!("ambiguous-{what}"), &files);
        assert_eq!(kind, Kind::Error(Code::AmbiguousName), "{what}: {text}");
        assert!(
            text.contains("`one`") && text.contains("`two`"),
            "{what}: {text}"
        );
        assert!(text.contains("(import one)"), "{what}: {text}");
    }
}

// The clash is only in the names they share: the rest of both modules
// is reached through `use`, and a prefix reaches the shared ones.
#[test]
fn two_used_modules_that_share_a_name_still_give_the_rest() {
    let (one, two) = (shared_names("one"), shared_names("two"));
    let main = "(use one)\n(use two)\n(import one)\n(import two)\n\
                (do (print (show (only-one))) (print \" \") (print (show (only-two))) (print \" \") (print (show (one/join \"a\" \"b\"))) (print \" \") (println (show (two/join \"a\" \"b\"))))";
    let files = [
        ("one.aba", one.as_str()),
        ("two.aba", two.as_str()),
        ("main.aba", main),
    ];
    assert_eq!(printed("ambiguous-rest", &files), ["one two one two"]);
}

/// Two modules that both export `shared`, and one with a var.
const MC: &str = r#"(contract helper [] str "c's private helper.")
(def helper (fn [] "c-helper"))
@public
(contract go [] str "Calls c's helper.")
(def go (fn [] (helper)))
@public
(contract shared [] str "c's shared.")
(def shared (fn [] "c-shared"))"#;
const MD: &str = r#"@public
(contract shared [] str "d's shared.")
(def shared (fn [] "d-shared"))"#;
const ME: &str = r#"@public
(contract counter i64 "e's counter.")
(var counter 0)"#;

#[test]
fn a_name_of_your_own_hides_one_a_use_brings() {
    // as an item of a Rust module hides one a glob import brings, in
    // whichever order they are written
    let own_after = "(use mc)\n(contract go [] str \"main's go.\")\n(def go (fn [] \"main-go\"))\n(println (go))";
    let own_before = "(var counter 100)\n(use me)\n(println (show counter))";
    let own_over_two = "(use mc)\n(use md)\n(contract shared [] str \"main's shared.\")\n(def shared (fn [] \"main-shared\"))\n(println (shared))";
    let cases = [
        ("own-after", own_after, "main-go"),
        ("own-before", own_before, "100"),
        ("own-over-two", own_over_two, "main-shared"),
    ];
    for (test, main, expected) in cases {
        let files = [
            ("mc.aba", MC),
            ("md.aba", MD),
            ("me.aba", ME),
            ("main.aba", main),
        ];
        assert_eq!(printed(test, &files), [expected], "{main}");
    }
}

#[test]
fn a_private_name_is_not_reached_by_its_full_path() {
    let secret = r#"(use aba/def)
(contract hidden [] i64 "Private.")
(def hidden (fn [] 41))
(contract Priv (struct [x:i64]) "A private type.")
@public
(contract open [] i64 "Public.")
(def open (fn [] 1))"#;
    for main in [
        "(import modt/secret)\n(modt/secret/hidden)",
        "(import modt/secret)\n(def p (modt/secret/Priv :x 3))",
    ] {
        let (kind, text) = failure(
            "full-path",
            &[("modt/secret.aba", secret), ("main.aba", main)],
        );
        assert!(matches!(kind, Kind::Error(_)), "{main}\n{text}");
    }
}

// One file is one module, and one module is one file

#[test]
fn two_files_cannot_be_one_module() {
    // `dup` is ./dup.aba for main.aba and ./mc/dup.aba for mc/z.aba
    let dup = |n: i64| {
        format!(
            "(use aba/def)\n@public\n(contract which [] i64 \"Which file.\")\n(def which (fn [] {n}))"
        )
    };
    let z = "(use aba/def)\n(import dup)\n@public\n(contract inner [] i64 \"Its own dup.\")\n(def inner (fn [] (dup/which)))";
    for main in [
        "(import mc/z)\n(import dup)\n(dup/which)",
        "(import dup)\n(import mc/z)\n(z/inner)",
    ] {
        let (kind, text) = failure(
            "two-files",
            &[
                ("dup.aba", &dup(1)),
                ("mc/dup.aba", &dup(2)),
                ("mc/z.aba", z),
                ("main.aba", main),
            ],
        );
        assert_eq!(kind, Kind::Error(Code::AlreadyDefined), "{main}\n{text}");
        assert!(text.contains("two files"), "{text}");
    }
}

#[test]
fn one_file_cannot_be_two_modules() {
    // mc/p.aba is `mc/p` for main.aba and `p` for mc/z.aba
    let p = "(use aba/def)\n@public\n(contract one [] i64 \"One.\")\n(def one (fn [] 1))";
    let z = "(use aba/def)\n(import p)\n@public\n(contract inner [] i64 \"Through p.\")\n(def inner (fn [] (p/one)))";
    let (kind, text) = failure(
        "two-names",
        &[
            ("mc/p.aba", p),
            ("mc/z.aba", z),
            ("main.aba", "(import mc/p)\n(import mc/z)\n(z/inner)"),
        ],
    );
    assert_eq!(kind, Kind::Error(Code::AlreadyDefined), "{text}");
    assert!(text.contains("already the module"), "{text}");
}

#[test]
fn a_failed_import_does_not_run_part_of_the_module() {
    let dir = folder(
        "failed-import-actions",
        &[
            (
                "partial.aba",
                "(println \"from failed import\") (+ 1 \"bad\")",
            ),
            ("main.aba", "(println \"from entry\") (import partial)"),
        ],
    );
    let run = run_main(&dir);
    assert_eq!(run.outcome, Outcome::Failed);
    assert_eq!(run.printed, ["from entry"], "{:?}", run.failure);
}
