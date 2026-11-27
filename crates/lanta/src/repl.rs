//! The terminal REPL: colouring, completion and hints as you type, then the
//! session for each form.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::IsTerminal;
use std::ops::Range;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use nu_ansi_term::{Color, Style};
use reedline::{
    ColumnarMenu, Completer, CompletionResult, Emacs, FileBackedHistory, Highlighter, Hinter,
    History, KeyCode, KeyModifiers, MenuBuilder, Prompt, PromptEditMode, PromptHistorySearch,
    Reedline, ReedlineEvent, ReedlineMenu, Signal, StyledText, Suggestion, ValidationResult,
    Validator, default_emacs_keybindings,
};

use crate::output;
use crate::session::{Event, Outcome, Session, interrupt};
use aba_core::errors::diagnostic::Colour;
use aba_core::reader::is_complete;
use aba_core::reader::token_length;

const BASE_TYPE_NAMES: [&str; 18] = [
    "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16", "u32", "u64", "u128", "usize", "f32",
    "f64", "char", "bool", "nil", "str",
];

/// How many typed lines `~/.aba_history` keeps.
pub const HISTORY_LINES: usize = 1_000;

/// Owner only, as typed lines may hold secrets.
#[cfg(unix)]
const HISTORY_FILE_MODE: u32 = 0o600;

/// The colour group of one piece of a typed line.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenClass {
    Paren,
    Square,
    Curly,
    Type,
    Keyword,
    SourceName,
    Str,
    Comment,
    Number,
    Plain,
}

fn is_delimiter(c: char) -> bool {
    c.is_whitespace() || "()[]{}\"#".contains(c)
}

fn token_class(token: &str) -> TokenClass {
    let digits = token.strip_prefix('-').unwrap_or(token);
    let is_number = digits.starts_with(|c: char| c.is_ascii_digit())
        && digits.chars().all(|c| c.is_ascii_digit() || c == '.');
    if token.starts_with(':') {
        TokenClass::Keyword
    } else if token.starts_with('^') {
        TokenClass::SourceName
    } else if is_number {
        TokenClass::Number
    } else if BASE_TYPE_NAMES.contains(&token)
        || token.starts_with(|c: char| c.is_ascii_uppercase())
    {
        TokenClass::Type
    } else {
        TokenClass::Plain
    }
}

/// Splits `line` into coloured pieces that together cover every byte.
pub fn classify(line: &str) -> Vec<(TokenClass, Range<usize>)> {
    let mut pieces = Vec::new();
    let mut pos = 0;
    while let Some(c) = line[pos..].chars().next() {
        let start = pos;
        let rest = &line[pos..];
        let (class, end) = if c.is_whitespace() {
            let len = rest
                .find(|c: char| !c.is_whitespace())
                .unwrap_or(rest.len());
            (TokenClass::Plain, start + len)
        } else if c == '#' {
            (
                TokenClass::Comment,
                start + rest.find('\n').unwrap_or(rest.len()),
            )
        } else if c == '"' {
            (TokenClass::Str, start + string_length(rest))
        } else if c == '\'' {
            (TokenClass::Str, start + char_length(rest))
        } else if c == '`' || c == ',' || c == '@' {
            (TokenClass::Plain, start + 1)
        } else if "()".contains(c) {
            (TokenClass::Paren, start + 1)
        } else if "[]".contains(c) {
            (TokenClass::Square, start + 1)
        } else if "{}".contains(c) {
            (TokenClass::Curly, start + 1)
        } else {
            let end = start + token_length(rest).max(1);
            let token = &line[start..end];
            match token.find(':') {
                // `name:Type`: the name is plain, `:Type` is the type
                Some(colon) if colon > 0 => {
                    pieces.push((TokenClass::Plain, start..start + colon));
                    pieces.push((TokenClass::Type, start + colon..end));
                    pos = end;
                    continue;
                }
                _ => (token_class(token), end),
            }
        };
        pieces.push((class, start..end));
        pos = end;
    }
    pieces
}

fn string_length(text: &str) -> usize {
    let mut escaped = false;
    for (index, c) in text.char_indices().skip(1) {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '"' => return index + 1,
            _ => {}
        }
    }
    text.len()
}

fn char_length(text: &str) -> usize {
    let mut chars = text.char_indices().skip(1);
    if let Some((_, '\\')) = chars.next() {
        chars.next();
    }
    match chars.next() {
        Some((index, '\'')) => index + 1,
        _ => text.len(),
    }
}

/// The word before `pos` and every name in `names` that starts with it.
pub fn complete(line: &str, pos: usize, names: &[String]) -> (Range<usize>, Vec<String>) {
    // a delimiter may be wider than one byte, such as a no-break space
    let start = line[..pos]
        .char_indices()
        .rev()
        .find(|&(_, c)| is_delimiter(c))
        .map_or(0, |(index, c)| index + c.len_utf8());
    let word = &line[start..pos];
    let matches = names
        .iter()
        .filter(|name| name.starts_with(word))
        .cloned()
        .collect();
    (start..pos, matches)
}

/// When `line` ends with a function name and a space, as in `(double `,
/// the contract head `lookup` gives for that name.
pub fn hint(line: &str, lookup: &dyn Fn(&str) -> Option<String>) -> Option<String> {
    if !line.ends_with(' ') {
        return None;
    }
    let mut open = Vec::new();
    for (index, c) in line.char_indices() {
        match c {
            '(' => open.push(index),
            ')' => {
                open.pop();
            }
            _ => {}
        }
    }
    let inside = &line[open.last()? + 1..];
    let name = inside.trim_end();
    if name.is_empty() || name.contains(is_delimiter) {
        return None;
    }
    lookup(name)
}

#[derive(Default)]
struct Known {
    names: Vec<String>,
    heads: HashMap<String, String>,
}

type Shared = Arc<Mutex<Known>>;

fn refresh(shared: &Shared, session: &Session) {
    let names = session.completions();
    let heads = names
        .iter()
        .filter_map(|name| session.contract_head(name).map(|head| (name.clone(), head)))
        .collect();
    if let Ok(mut known) = shared.lock() {
        *known = Known { names, heads };
    }
}

fn style(class: TokenClass) -> Style {
    match class {
        TokenClass::Paren => Color::Fixed(245).normal(),
        TokenClass::Square => Color::Yellow.normal(),
        TokenClass::Curly => Color::Purple.normal(),
        TokenClass::Type => Color::Green.normal(),
        TokenClass::Keyword => Color::Magenta.normal(),
        TokenClass::SourceName => Color::Blue.normal(),
        TokenClass::Str => Color::Fixed(180).normal(),
        TokenClass::Comment => Color::DarkGray.italic(),
        TokenClass::Number => Color::Cyan.normal(),
        TokenClass::Plain => Style::new(),
    }
}

struct AbaHighlighter;

impl Highlighter for AbaHighlighter {
    fn highlight(&self, line: &str, _cursor: usize) -> StyledText {
        let mut styled = StyledText::new();
        for (class, range) in classify(line) {
            styled.push((style(class), line[range].to_string()));
        }
        styled
    }
}

struct AbaCompleter(Shared);

impl Completer for AbaCompleter {
    fn complete(&mut self, line: &str, pos: usize) -> CompletionResult {
        let names = self.0.lock().map(|k| k.names.clone()).unwrap_or_default();
        let (range, matches) = complete(line, pos, &names);
        let suggestions: Vec<Suggestion> = matches
            .into_iter()
            .map(|value| Suggestion {
                value,
                span: reedline::Span::new(range.start, range.end),
                append_whitespace: true,
                ..Suggestion::default()
            })
            .collect();
        CompletionResult::fresh(suggestions)
    }
}

struct AbaHinter(Shared);

impl Hinter for AbaHinter {
    fn handle(
        &mut self,
        line: &str,
        pos: usize,
        _: &dyn History,
        use_ansi_coloring: bool,
        _: &str,
    ) -> String {
        if pos != line.len() {
            return String::new();
        }
        let heads = self.0.lock().map(|k| k.heads.clone()).unwrap_or_default();
        let found = hint(line, &|name| heads.get(name).cloned()).unwrap_or_default();
        if use_ansi_coloring && !found.is_empty() {
            Style::new().dimmed().paint(found).to_string()
        } else {
            found
        }
    }

    // A hint shows the contract; accepting it must not type it into the code.
    fn complete_hint(&self) -> String {
        String::new()
    }

    fn next_hint_token(&self) -> String {
        String::new()
    }
}

struct AbaValidator;

impl Validator for AbaValidator {
    fn validate(&self, line: &str) -> ValidationResult {
        if is_complete(line) {
            ValidationResult::Complete
        } else {
            ValidationResult::Incomplete
        }
    }
}

struct AbaPrompt;

impl Prompt for AbaPrompt {
    fn render_prompt_left(&self) -> Cow<'_, str> {
        Cow::Borrowed("")
    }

    fn render_prompt_right(&self) -> Cow<'_, str> {
        Cow::Borrowed("")
    }

    fn render_prompt_indicator(&self, _: PromptEditMode) -> Cow<'_, str> {
        Cow::Borrowed("aba> ")
    }

    fn render_prompt_multiline_indicator(&self) -> Cow<'_, str> {
        Cow::Borrowed("...> ")
    }

    fn render_prompt_history_search_indicator(&self, search: PromptHistorySearch) -> Cow<'_, str> {
        Cow::Owned(format!("(search: {}) ", search.term))
    }
}

/// The colour setting for output: on only when stdout is a terminal.
pub fn output_colour() -> Colour {
    if std::io::stdout().is_terminal() {
        Colour::On
    } else {
        Colour::Off
    }
}

fn write_printed(event: &Event) {
    match event {
        Event::Printed(text) => output::write_out(text),
        Event::PrintedError(text) => output::write_err(text),
        _ => {}
    }
}

fn print_line(text: &str) {
    output::write_line(text);
}

/// Ends the program in `session`, printing what dropping its top-level
/// values prints, and a failure. `Outcome::Failed` when a drop failed.
pub fn finish_and_print(session: &mut Session, colour: Colour) -> Outcome {
    let mut failures = Vec::new();
    session.finish(&mut |event| match event {
        Event::Printed(_) | Event::PrintedError(_) => write_printed(&event),
        Event::Failure(_) | Event::Interrupted => failures.push(event),
        _ => {}
    });
    for failure in &failures {
        print_line(&session.render(failure, colour));
    }
    match failures.is_empty() {
        true => Outcome::Ran,
        false => Outcome::Failed,
    }
}

/// Runs `source` in `session`, printing each event as it happens.
pub fn run_and_print(session: &mut Session, source: &str, colour: Colour) -> Outcome {
    let mut failures = Vec::new();
    let outcome = session.run(source, &mut |event| match event {
        Event::Printed(_) | Event::PrintedError(_) => write_printed(&event),
        _ => match event.render(colour) {
            Some(text) => print_line(&text),
            None => failures.push(event),
        },
    });
    for failure in &failures {
        print_line(&session.render(failure, colour));
    }
    outcome
}

/// Makes sure the history file at `path` exists and only its owner can read
/// it, as typed lines may hold secrets. One that exists keeps its lines.
pub fn prepare_history_file(path: &std::path::Path) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(HISTORY_FILE_MODE);
    }
    match options.open(path) {
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => restrict_to_owner(path),
        Err(error) => Err(error),
    }
}

#[cfg(unix)]
fn restrict_to_owner(path: &std::path::Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut permissions = std::fs::metadata(path)?.permissions();
    if permissions.mode() & 0o777 != HISTORY_FILE_MODE {
        permissions.set_mode(HISTORY_FILE_MODE);
        std::fs::set_permissions(path, permissions)?;
    }
    Ok(())
}

#[cfg(not(unix))]
fn restrict_to_owner(_path: &std::path::Path) -> std::io::Result<()> {
    Ok(())
}

fn line_editor(shared: &Shared) -> Reedline {
    let mut keybindings = default_emacs_keybindings();
    keybindings.add_binding(
        KeyModifiers::NONE,
        KeyCode::Tab,
        ReedlineEvent::UntilFound(vec![
            ReedlineEvent::Menu("completion_menu".to_string()),
            ReedlineEvent::MenuNext,
        ]),
    );
    let menu = ColumnarMenu::default().with_name("completion_menu");
    let editor = Reedline::create()
        .with_highlighter(Box::new(AbaHighlighter))
        .with_completer(Box::new(AbaCompleter(shared.clone())))
        .with_hinter(Box::new(AbaHinter(shared.clone())))
        .with_validator(Box::new(AbaValidator))
        .with_menu(ReedlineMenu::EngineCompleter(Box::new(menu)))
        .with_edit_mode(Box::new(Emacs::new(keybindings)));
    let path = std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".aba_history"));
    let history = path.map(|path| match prepare_history_file(&path) {
        Ok(()) => FileBackedHistory::with_file(HISTORY_LINES, path).map_err(|e| e.to_string()),
        Err(error) => Err(error.to_string()),
    });
    match history {
        Some(Ok(history)) => editor.with_history(Box::new(history)),
        Some(Err(error)) => {
            eprintln!("warning: history is off: {error}");
            editor
        }
        None => {
            eprintln!("warning: history is off: HOME is not set");
            editor
        }
    }
}

/// The interactive REPL on `session`: reads forms until Ctrl-D.
pub fn run(mut session: Session) -> std::io::Result<()> {
    if let Err(error) = ctrlc::set_handler(interrupt) {
        eprintln!("warning: Ctrl-C cannot stop a running form: {error}");
    }
    let shared = Shared::default();
    refresh(&shared, &session);
    let mut editor = line_editor(&shared);
    let colour = output_colour();
    loop {
        match editor.read_line(&AbaPrompt)? {
            Signal::Success(source) => {
                run_and_print(&mut session, &source, colour);
                refresh(&shared, &session);
            }
            Signal::CtrlD => {
                // the REPL ends either way; a failed drop was printed
                let _ = finish_and_print(&mut session, colour);
                return Ok(());
            }
            _ => {}
        }
    }
}
