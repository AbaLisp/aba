//! Decodes records from an Aba program and places panics in Aba source.

use std::ops::Range;

use aba_core::errors::diagnostic::{Call, Diagnostic};
use aba_core::errors::span::Span;

const RECORD_START: u8 = 0x1e;
const FIELD_GAP: char = '\u{1f}';
const STACK_OVERFLOW: &[u8] = b"has overflowed its stack";

/// What a built program's panic is placed by: the Aba place of each
/// number it may carry, and the name of each function its calls name.
#[derive(Clone, Debug, Default)]
pub struct Places {
    pub numbered: Vec<Span>,
    pub frames: Vec<String>,
}

pub(crate) enum Record {
    Printed(String),
    PrintedError(String),
    Value { value: String, ty: String },
    Form(usize),
    Panic(Diagnostic),
}

/// Separates the ordinary stderr of a compiled Aba program from its panics.
#[derive(Default)]
pub struct ErrorReader {
    held: Vec<u8>,
    overflow_prefix: Option<Vec<u8>>,
}

impl ErrorReader {
    /// Reads stderr from a script and reports a Rust stack overflow as an Aba panic.
    pub fn with_stack_overflow() -> Self {
        Self {
            overflow_prefix: Some(Vec::new()),
            ..Self::default()
        }
    }

    /// Takes the next bytes and gives ordinary stderr and panics with their Aba places.
    pub fn feed(
        &mut self,
        bytes: &[u8],
        numbered: &[Span],
        frames: &[String],
    ) -> (Vec<u8>, Vec<Diagnostic>) {
        self.held.extend_from_slice(bytes);
        let mut text = self.finish();
        let mut panics: Vec<Diagnostic> = Vec::new();
        loop {
            let Some(start) = self.held.iter().position(|byte| *byte == RECORD_START) else {
                text.append(&mut self.held);
                break;
            };
            text.extend(self.held.drain(..start));
            let Some((kind, payload)) = record_frame(&self.held) else {
                break;
            };
            let end = payload.end;
            let Some(payload) = self.held.get(payload) else {
                break;
            };
            if let Record::Panic(panic) = decode(kind, payload, numbered, frames) {
                panics.push(panic);
            }
            self.held.drain(..end);
        }
        if let Some(prefix) = &mut self.overflow_prefix {
            if let Some(panic) = stack_overflow(&text) {
                return (Vec::new(), vec![panic]);
            }
            if panics.is_empty() {
                // Hold only bytes that could start the message in the next read.
                let longest = text.len().min(STACK_OVERFLOW.len() - 1);
                if let Some(length) = (1..=longest)
                    .rev()
                    .find(|length| text.ends_with(&STACK_OVERFLOW[..*length]))
                {
                    *prefix = text.split_off(text.len() - length);
                }
            }
        }
        (text, panics)
    }

    /// Gives ordinary stderr held for a possible stack overflow at the end of the stream.
    /// Incomplete Aba records do not produce output.
    pub fn finish(&mut self) -> Vec<u8> {
        self.overflow_prefix
            .as_mut()
            .map_or_else(Vec::new, std::mem::take)
    }
}

pub(crate) fn stack_overflow(stderr: &[u8]) -> Option<Diagnostic> {
    stderr
        .windows(STACK_OVERFLOW.len())
        .any(|part| part == STACK_OVERFLOW)
        .then(|| {
            Diagnostic::panic("the stack ran out")
                .help("a function calls itself too deep: give it an end, or use a loop")
        })
}

fn record_frame(bytes: &[u8]) -> Option<(u8, Range<usize>)> {
    let kind = *bytes.get(1)?;
    let header = bytes.get(2..)?;
    let colon = header.iter().position(|byte| *byte == b':')?;
    let length = std::str::from_utf8(&header[..colon])
        .ok()?
        .parse::<usize>()
        .ok()?;
    let start = colon + 3;
    Some((kind, start..start.checked_add(length)?))
}

fn decode(kind: u8, payload: &[u8], numbered: &[Span], frames: &[String]) -> Record {
    let payload = String::from_utf8_lossy(payload);
    match kind {
        b'P' => Record::Printed(payload.into_owned()),
        b'E' => Record::PrintedError(payload.into_owned()),
        b'F' => Record::Form(payload.parse().unwrap_or(0)),
        b'V' => {
            let mut fields = payload.split(FIELD_GAP);
            Record::Value {
                value: fields.next().unwrap_or_default().to_string(),
                ty: fields.next().unwrap_or_default().to_string(),
            }
        }
        _ => Record::Panic(panic_at(&payload, numbered, frames)),
    }
}

fn panic_at(payload: &str, numbered: &[Span], frames: &[String]) -> Diagnostic {
    let mut fields = payload.split(FIELD_GAP);
    let mut next = || fields.next().unwrap_or_default();
    let place = next().parse::<usize>().unwrap_or(usize::MAX);
    let mut panic = Diagnostic::panic(next());
    if let Some(span) = numbered.get(place) {
        panic = panic.at(*span);
    }
    let label = next();
    if !label.is_empty() {
        panic = panic.label(label);
    }
    let help = next();
    if !help.is_empty() {
        panic = panic.help(help);
    }
    let calls: Vec<Call> = next()
        .split(',')
        .filter_map(|call| {
            let (function, place) = call.split_once(':')?;
            Some(Call {
                function: frames.get(function.parse::<usize>().ok()?)?.clone(),
                span: *numbered.get(place.parse::<usize>().ok()?)?,
            })
        })
        .collect();
    panic.calls(calls)
}

pub(crate) fn records_in(written: &[u8], numbered: &[Span], frames: &[String]) -> Vec<Record> {
    let mut records: Vec<Record> = Vec::new();
    let mut remaining = written;
    while let Some(first) = remaining.first() {
        if *first != RECORD_START {
            let end = remaining
                .iter()
                .position(|byte| *byte == RECORD_START)
                .unwrap_or(remaining.len());
            let text = String::from_utf8_lossy(&remaining[..end]);
            records.push(Record::Printed(text.into_owned()));
            remaining = &remaining[end..];
            continue;
        }
        let Some((kind, payload)) = record_frame(remaining) else {
            break;
        };
        let end = payload.end.min(remaining.len());
        records.push(decode(
            kind,
            &remaining[payload.start..end],
            numbered,
            frames,
        ));
        remaining = &remaining[end..];
    }
    records
}
