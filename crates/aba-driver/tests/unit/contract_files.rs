//! Contract files: `queue.contracts.aba` beside `queue.aba` is the module's
//! public interface, and the module must define all of it.

use std::path::PathBuf;

use aba_core::errors::codes::Code;
use aba_core::errors::diagnostic::{Colour, Kind};
use aba_driver::session::{Event, Outcome, with_big_stack};

fn folder(test: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("aba-contracts-{test}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (path, text) in files {
        std::fs::write(dir.join(path), text).unwrap();
    }
    dir
}

fn run_main(dir: PathBuf) -> (Outcome, String, Option<Kind>) {
    with_big_stack(move || {
        let mut session = crate::support::session();
        let mut events = Vec::new();
        let outcome = session.run_file(&dir.join("main.aba"), &mut |e| events.push(e));
        let failure = events.iter().find_map(|e| match e {
            Event::Failure(d) => Some(d.kind),
            _ => None,
        });
        let text: Vec<String> = events
            .iter()
            .map(|e| session.render(e, Colour::Off))
            .collect();
        (outcome, text.join("\n"), failure)
    })
}

const CONTRACTS: &str = r#"@public (contract new [] Vector<i64> "An empty queue.")
@public (contract size [Vector<i64>] usize "How many it holds.")"#;

#[test]
fn contract_files_can_keep_helpers_private() {
    let dir = folder(
        "mixed-visibility",
        &[
            (
                "queue.contracts.aba",
                r#"
@public
(contract size [] i32 "Public size.")
(contract helper [] i32 "Internal size.")
"#,
            ),
            (
                "queue.aba",
                "(use aba/def) (defn size [] (helper)) (defn helper [] 7)",
            ),
            ("main.aba", "(import queue) (println (show (queue/size)))"),
        ],
    );
    let (outcome, text, _) = run_main(dir.clone());
    assert_eq!(outcome, Outcome::Ran, "{text}");
    assert_eq!(text, "7");

    std::fs::write(dir.join("main.aba"), "(import queue) (queue/helper)").unwrap();
    let (_, text, failure) = run_main(dir);
    assert!(failure.is_some(), "{text}");
    assert!(text.contains("`queue/helper` is private"), "{text}");
}

#[test]
fn an_early_type_retains_its_explicit_visibility() {
    let cases = [
        ("@public", Outcome::Ran, ""),
        (
            "",
            Outcome::Failed,
            "public signature exposes private type or trait `Item`",
        ),
    ];
    for (index, (visibility, expected, diagnostic)) in cases.into_iter().enumerate() {
        let contracts = format!(
            "@public (contract item [] Item)\n{visibility} (contract Item (struct [id:i64]))"
        );
        let dir = folder(
            &format!("early-item-{index}"),
            &[
                ("items.contracts.aba", &contracts),
                ("items.aba", "(use aba/def) (defn item [] (Item :id 7))"),
                (
                    "main.aba",
                    "(import items) (contract exposed [items/Item] nil)",
                ),
            ],
        );
        let (outcome, text, _) = run_main(dir);
        assert_eq!(outcome, expected, "{text}");
        assert!(text.contains(diagnostic), "{text}");
    }
}

#[test]
fn a_contract_file_can_define_its_own_annotation_for_a_later_type() {
    let dir = folder(
        "early-custom-visibility",
        &[
            (
                "items.contracts.aba",
                r#"
@public (contract item [] Item)
(defannotation shared :on [struct-contract] [] `[public])
@shared (contract Item (struct [id:i64]))
"#,
            ),
            ("items.aba", "(use aba/def) (defn item [] (Item :id 7))"),
            (
                "main.aba",
                "(import items) (contract exposed [items/Item] nil)",
            ),
        ],
    );
    let (outcome, text, _) = run_main(dir.clone());
    assert_eq!(outcome, Outcome::Ran, "{text}");

    let contracts = dir.join("items.contracts.aba");
    let bad_template = std::fs::read_to_string(&contracts)
        .unwrap()
        .replace("`[public]", "`[(derive Fake)]");
    std::fs::write(contracts, bad_template).unwrap();
    let (outcome, text, _) = run_main(dir);
    assert_eq!(outcome, Outcome::Failed, "{text}");
    assert!(
        text.contains("`Fake` cannot be derived") && text.contains("macro template at"),
        "{text}"
    );
}

#[test]
fn a_contract_file_is_what_the_module_exports() {
    let body = "(use aba/def) (defn new [] [])\n(defn size [q] (len q))\n(contract helper [] i64 \"Not shared.\")\n(defn helper [] 1)";
    let dir = folder(
        "exports",
        &[
            ("queue.contracts.aba", CONTRACTS),
            ("queue.aba", body),
            (
                "main.aba",
                "(import queue)\n(println (show (queue/size (queue/new))))",
            ),
        ],
    );
    let (outcome, text, _) = run_main(dir);
    assert_eq!(outcome, Outcome::Ran, "{text}");
    assert_eq!(text, "0");
}

#[test]
fn a_module_must_define_every_contract_in_its_contract_file() {
    let dir = folder(
        "missing",
        &[
            ("queue.contracts.aba", CONTRACTS),
            ("queue.aba", "(use aba/def) (defn new [] [])"),
            ("main.aba", "(import queue)"),
        ],
    );
    let (_, text, failure) = run_main(dir);
    assert_eq!(failure, Some(Kind::Error(Code::BadForm)), "{text}");
    assert!(text.contains("`size`"), "{text}");
    let dir = folder(
        "no-body",
        &[
            ("queue.contracts.aba", CONTRACTS),
            ("main.aba", "(import queue)"),
        ],
    );
    let (_, text, _) = run_main(dir);
    assert!(text.contains("`new`") && text.contains("`size`"), "{text}");
}

#[test]
fn a_contract_file_holds_only_contracts() {
    let dir = folder(
        "only",
        &[
            (
                "queue.contracts.aba",
                "(contract new [] i64 \"N.\")\n(defn new [] 1)",
            ),
            ("queue.aba", ""),
            ("main.aba", "(import queue)"),
        ],
    );
    let (_, text, failure) = run_main(dir);
    assert_eq!(failure, Some(Kind::Error(Code::BadForm)), "{text}");
}

#[test]
fn imported_aliases_keep_their_c_type() {
    let dir = folder(
        "type-alias",
        &[
            (
                "numbers.contracts.aba",
                "@public (contract CInt (alias i32) \"C int.\")",
            ),
            ("numbers.aba", ""),
            (
                "main.aba",
                "(import numbers)\n@(extern \"C\")\n(contract abs [numbers/CInt] numbers/CInt \"Absolute value.\")\n(println (show (abs -4)))",
            ),
        ],
    );
    let (outcome, text, _) = run_main(dir);
    assert_eq!(outcome, Outcome::Ran, "{text}");
    assert!(text.contains('4'), "{text}");
}
