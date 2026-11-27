use lanta::repl::{TokenClass, classify, complete, hint};

/// The pieces of `line` that are not whitespace, with their classes.
fn pieces(line: &str) -> Vec<(TokenClass, &str)> {
    classify(line)
        .into_iter()
        .map(|(class, range)| (class, &line[range]))
        .filter(|(_, text)| !text.trim().is_empty())
        .collect()
}

#[test]
fn each_part_of_a_line_gets_its_colour_group() {
    use TokenClass::*;
    let cases: [(&str, Vec<(TokenClass, &str)>); 4] = [
        (
            r#"(def name:String "x") # c"#,
            vec![
                (Paren, "("),
                (Plain, "def"),
                (Plain, "name"),
                (Type, ":String"),
                (Str, "\"x\""),
                (Paren, ")"),
                (Comment, "# c"),
            ],
        ),
        (
            "[1 {:a ^src}]",
            vec![
                (Square, "["),
                (Number, "1"),
                (Curly, "{"),
                (Keyword, ":a"),
                (SourceName, "^src"),
                (Curly, "}"),
                (Square, "]"),
            ],
        ),
        (
            "(contract d [i64] Vector<i64>)",
            vec![
                (Paren, "("),
                (Plain, "contract"),
                (Plain, "d"),
                (Square, "["),
                (Type, "i64"),
                (Square, "]"),
                (Type, "Vector<i64>"),
                (Paren, ")"),
            ],
        ),
        (
            r#"(print "ab"#,
            vec![(Paren, "("), (Plain, "print"), (Str, "\"ab")],
        ),
    ];
    for (line, expected) in cases {
        assert_eq!(pieces(line), expected, "line: {line}");
    }
}

#[test]
fn the_pieces_cover_the_whole_line() {
    let line = "(def  a:i64 [1 2]) # end";
    let mut next = 0;
    for (_, range) in classify(line) {
        assert_eq!(range.start, next, "{line}");
        next = range.end;
    }
    assert_eq!(next, line.len());
}

#[test]
fn tab_completes_names_that_start_with_the_word_before_the_cursor() {
    let names: Vec<String> = ["+", "def", "doc", "double"].map(String::from).to_vec();
    let cases = [
        ("(do", 3, 1..3, vec!["doc", "double"]),
        ("(", 1, 1..1, vec!["+", "def", "doc", "double"]),
        ("(+ 1 (dou", 9, 6..9, vec!["double"]),
        ("(zz", 3, 1..3, vec![]),
        ("(do 1)", 3, 1..3, vec!["doc", "double"]),
    ];
    for (line, pos, range, expected) in cases {
        let (got_range, got) = complete(line, pos, &names);
        assert_eq!(got_range, range, "line: {line}");
        assert_eq!(got, expected, "line: {line}");
    }
}

#[test]
fn a_hint_shows_the_contract_after_a_function_name_and_a_space() {
    let lookup =
        |name: &str| (name == "double").then(|| "(contract double [i64] -> i64)".to_string());
    let head = Some("(contract double [i64] -> i64)".to_string());
    let cases = [
        ("(double ", head.clone()),
        ("(+ 1 (double ", head.clone()),
        ("(double", None),
        ("(double 2", None),
        ("(zzz ", None),
        ("", None),
    ];
    for (line, expected) in cases {
        assert_eq!(hint(line, &lookup), expected, "line: {line}");
    }
}

#[cfg(unix)]
#[test]
fn the_history_file_is_made_private_and_an_existing_one_is_tightened() {
    use std::os::unix::fs::PermissionsExt;

    use lanta::repl::prepare_history_file;

    let dir = std::env::temp_dir().join(format!("aba-repl-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(".aba_history");
    let _ = std::fs::remove_file(&path);

    prepare_history_file(&path).unwrap();
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "a new file: {mode:o}");

    std::fs::write(&path, "(def kept 1)\n").unwrap();
    std::fs::set_permissions(&path, PermissionsExt::from_mode(0o644)).unwrap();
    prepare_history_file(&path).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "(def kept 1)\n");
    let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o600, "an existing file: {mode:o}");
}

#[test]
fn tab_completes_the_word_after_a_space_wider_than_one_byte() {
    let names: Vec<String> = ["print", "xs"].map(String::from).to_vec();
    for space in ['\u{a0}', '\u{3000}', '\u{2028}', '\u{85}'] {
        let line = format!("(prin{space}x");
        let word = line.len() - 1;
        let (range, matches) = complete(&line, line.len(), &names);
        assert_eq!(range, word..line.len(), "line: {line:?}");
        assert_eq!(matches, ["xs"], "line: {line:?}");
        let line = format!("(print{space}");
        let (range, _) = complete(&line, line.len(), &names);
        assert_eq!(range, line.len()..line.len(), "line: {line:?}");
    }
}
