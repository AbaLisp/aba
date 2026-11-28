//! Reading JSON, as much as rustc's error messages need.

#[derive(Clone, Debug, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Number(f64),
    Text(String),
    List(Vec<Json>),
    Object(Vec<Member>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Member {
    pub name: String,
    pub value: Json,
}

impl Json {
    /// The value `text` holds, or `None` when it is not one JSON value.
    pub fn parse(text: &str) -> Option<Json> {
        let mut reader = Reader {
            letters: text.chars().collect(),
            at: 0,
        };
        let value = reader.value()?;
        reader.skip_space();
        (reader.at == reader.letters.len()).then_some(value)
    }

    pub fn member(&self, name: &str) -> Option<&Json> {
        match self {
            Json::Object(members) => members
                .iter()
                .find(|member| member.name == name)
                .map(|member| &member.value),
            _ => None,
        }
    }

    pub fn as_text(&self) -> Option<&str> {
        match self {
            Json::Text(text) => Some(text),
            _ => None,
        }
    }

    /// The value as a whole number that is not negative.
    pub fn as_index(&self) -> Option<usize> {
        match self {
            Json::Number(number) if *number >= 0.0 => Some(*number as usize),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(truth) => Some(*truth),
            _ => None,
        }
    }

    /// The items of a list. Empty for any other value.
    pub fn items(&self) -> &[Json] {
        match self {
            Json::List(items) => items,
            _ => &[],
        }
    }
}

struct Reader {
    letters: Vec<char>,
    at: usize,
}

impl Reader {
    fn peek(&self) -> Option<char> {
        self.letters.get(self.at).copied()
    }

    fn skip_space(&mut self) {
        while self.peek().is_some_and(char::is_whitespace) {
            self.at += 1;
        }
    }

    fn word(&mut self, word: &str) -> bool {
        let wanted: Vec<char> = word.chars().collect();
        let found = self.letters.get(self.at..self.at + wanted.len());
        if found != Some(wanted.as_slice()) {
            return false;
        }
        self.at += wanted.len();
        true
    }

    fn value(&mut self) -> Option<Json> {
        self.skip_space();
        match self.peek()? {
            '{' => self.object(),
            '[' => self.list(),
            '"' => self.text().map(Json::Text),
            't' => self.word("true").then_some(Json::Bool(true)),
            'f' => self.word("false").then_some(Json::Bool(false)),
            'n' => self.word("null").then_some(Json::Null),
            _ => self.number(),
        }
    }

    fn number(&mut self) -> Option<Json> {
        let start = self.at;
        let is_part = |letter: char| letter.is_ascii_digit() || "+-.eE".contains(letter);
        while self.peek().is_some_and(is_part) {
            self.at += 1;
        }
        let written: String = self.letters[start..self.at].iter().collect();
        written.parse::<f64>().ok().map(Json::Number)
    }

    fn text(&mut self) -> Option<String> {
        self.at += 1;
        let mut out = String::new();
        loop {
            let letter = self.peek()?;
            self.at += 1;
            match letter {
                '"' => return Some(out),
                '\\' => out.push(self.escaped()?),
                other => out.push(other),
            }
        }
    }

    fn escaped(&mut self) -> Option<char> {
        let letter = self.peek()?;
        self.at += 1;
        Some(match letter {
            'n' => '\n',
            't' => '\t',
            'r' => '\r',
            'b' => '\u{8}',
            'f' => '\u{c}',
            'u' => {
                let digits: String = self.letters.get(self.at..self.at + 4)?.iter().collect();
                self.at += 4;
                let code = u32::from_str_radix(&digits, 16).ok()?;
                // Half of a pair stands for no character by itself.
                char::from_u32(code).unwrap_or('\u{fffd}')
            }
            other => other,
        })
    }

    fn list(&mut self) -> Option<Json> {
        self.at += 1;
        let mut items: Vec<Json> = Vec::new();
        loop {
            self.skip_space();
            if self.peek()? == ']' {
                self.at += 1;
                return Some(Json::List(items));
            }
            items.push(self.value()?);
            self.skip_space();
            if self.peek()? == ',' {
                self.at += 1;
            }
        }
    }

    fn object(&mut self) -> Option<Json> {
        self.at += 1;
        let mut members: Vec<Member> = Vec::new();
        loop {
            self.skip_space();
            if self.peek()? == '}' {
                self.at += 1;
                return Some(Json::Object(members));
            }
            let name = self.text()?;
            self.skip_space();
            if self.peek()? != ':' {
                return None;
            }
            self.at += 1;
            let value = self.value()?;
            members.push(Member { name, value });
            self.skip_space();
            if self.peek()? == ',' {
                self.at += 1;
            }
        }
    }
}
