//! Boomerang Australia UI protocol v1.
//!
//! Transport frames are `<type><utf8-byte-length>\n<payload-bytes>` on port
//! 2048, with a maximum payload of 65536 bytes. Structured payloads are JSON
//! objects matching `PROTOCOL.md` / `schema.json`. This module deliberately
//! uses a small std-only JSON reader and writer so the crate stays
//! dependency-free.

use std::fmt::Write as FmtWrite;
use std::io::{self, BufRead, BufReader};
use std::net::TcpStream;
use std::time::Duration;

pub const PORT: u16 = 2048;
pub const MAX_FRAME: usize = 65536;
pub const HELLO_TIMEOUT: Duration = Duration::from_millis(100);

/// One decoded transport frame, before JSON interpretation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawFrame {
    pub kind: char,
    pub payload: String,
}

/// `H` payload: `{"v":1,"structured":true,"ui":"..."}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hello {
    pub v: u32,
    pub structured: bool,
    pub ui: String,
}

/// `M` payload: `{"kind":"message","text":"..."}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message {
    pub text: String,
}

/// The UI presentation mode of a prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PromptMode {
    Cards,
    Buttons,
    Text,
}

impl PromptMode {
    pub fn as_str(self) -> &'static str {
        match self {
            PromptMode::Cards => "cards",
            PromptMode::Buttons => "buttons",
            PromptMode::Text => "text",
        }
    }

    fn from_str(value: &str) -> Option<Self> {
        match value {
            "cards" => Some(PromptMode::Cards),
            "buttons" => Some(PromptMode::Buttons),
            "text" => Some(PromptMode::Text),
            _ => None,
        }
    }
}

/// One selectable entry of a prompt. Attributes keep their insertion order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub id: String,
    pub label: String,
    pub attributes: Vec<(String, String)>,
}

/// Engine-facing prompt. The transport assigns `id` before sending a `P` frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prompt {
    pub id: String,
    pub title: String,
    pub mode: PromptMode,
    pub choices: Vec<Choice>,
    pub allow_text: bool,
}

/// `A` payload: `{"id":"p1","value":"A"}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub id: String,
    pub value: String,
}

/// `F` payload: `{"kind":"finish","text":"..."}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finish {
    pub text: String,
}

/// Trim spaces, tabs and line breaks, as the original input parser did.
pub fn trim(input: &str) -> String {
    input
        .trim_matches(|c| matches!(c, ' ' | '\t' | '\r' | '\n'))
        .to_owned()
}

/// Parse a non-negative decimal integer, returning -1 for anything else.
pub fn number(input: &str) -> i32 {
    let value = trim(input);
    let value = value.strip_prefix('+').unwrap_or(&value);
    let bytes = value.as_bytes();
    if bytes.is_empty() || !bytes[0].is_ascii_digit() {
        return -1;
    }
    if !bytes.iter().all(|byte| byte.is_ascii_digit()) {
        return -1;
    }
    value.parse().unwrap_or(-1)
}

/// Serialise a frame. The length prefix counts UTF-8 bytes, not characters.
pub fn encode_frame(kind: char, payload: &str) -> Result<Vec<u8>, String> {
    if !kind.is_ascii() {
        return Err("Frame type must be an ASCII character.".to_owned());
    }
    let bytes = payload.as_bytes();
    if bytes.len() > MAX_FRAME {
        return Err(format!("Frame payload exceeds {} bytes.", MAX_FRAME));
    }
    let mut out = Vec::with_capacity(bytes.len() + 8);
    out.extend_from_slice(kind.to_string().as_bytes());
    out.extend_from_slice(bytes.len().to_string().as_bytes());
    out.push(b'\n');
    out.extend_from_slice(bytes);
    Ok(out)
}

/// Read one frame. A missing or malformed header is treated as end-of-stream,
/// matching the original text protocol's behaviour; real I/O errors propagate.
pub fn decode_frame(reader: &mut impl BufRead) -> io::Result<Option<RawFrame>> {
    let mut header = String::new();
    if reader.read_line(&mut header)? == 0 || !header.ends_with('\n') {
        return Ok(None);
    }
    header.pop();
    let bytes = header.as_bytes();
    if bytes.len() < 2 || bytes.len() > 7 || !bytes[0].is_ascii() {
        return Ok(None);
    }
    let kind = bytes[0] as char;
    let size_text = &header[1..];
    if size_text.is_empty() || !size_text.bytes().all(|byte| byte.is_ascii_digit()) {
        return Ok(None);
    }
    let size: usize = match size_text.parse() {
        Ok(size) => size,
        Err(_) => return Ok(None),
    };
    if size > MAX_FRAME {
        return Ok(None);
    }
    let mut payload = vec![0u8; size];
    reader.read_exact(&mut payload)?;
    Ok(Some(RawFrame {
        kind,
        payload: String::from_utf8_lossy(&payload).into_owned(),
    }))
}

/// Read the next frame and accept it only as a valid v1 hello frame.
pub fn read_hello(reader: &mut impl BufRead) -> io::Result<Option<Hello>> {
    match decode_frame(reader)? {
        Some(frame) if frame.kind == 'H' => Ok(Hello::from_json(&frame.payload).ok()),
        _ => Ok(None),
    }
}

/// Probe a freshly accepted TCP connection for a hello frame.
///
/// A short read timeout keeps legacy clients (which send nothing first) from
/// blocking the server. The timeout is cleared before returning so normal
/// reads remain blocking.
pub fn detect_hello(
    reader: &mut BufReader<TcpStream>,
    timeout: Duration,
) -> io::Result<Option<Hello>> {
    reader.get_ref().set_read_timeout(Some(timeout))?;
    let result = match read_hello(reader) {
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
            ) =>
        {
            Ok(None)
        }
        other => other,
    };
    reader.get_ref().set_read_timeout(None)?;
    result
}

/// Render a prompt back into the exact legacy `Q` frame text.
pub fn render_prompt(prompt: &Prompt) -> String {
    let mut out = String::new();
    out.push('\n');
    out.push_str(&prompt.title);
    out.push('\n');

    match prompt.mode {
        PromptMode::Cards => {
            for choice in &prompt.choices {
                let attribute = |key: &str| -> &str {
                    choice
                        .attributes
                        .iter()
                        .find(|(name, _)| name.as_str() == key)
                        .map(|(_, value)| value.as_str())
                        .unwrap_or("")
                };
                let _ = writeln!(
                    out,
                    "  [{}] {} ({}), {} | {} | {} | {}",
                    choice.id,
                    choice.label,
                    attribute("Number"),
                    attribute("Region"),
                    attribute("Collection"),
                    attribute("Animal"),
                    attribute("Activity")
                );
            }
            out.push_str("Type a card letter or symbol: ");
        }
        PromptMode::Buttons => {
            for choice in &prompt.choices {
                let points = choice
                    .attributes
                    .iter()
                    .find(|(name, _)| name.as_str() == "Points")
                    .map(|(_, value)| value.as_str());
                match points {
                    Some(points) => {
                        let _ = writeln!(out, "  {}) {}, {} points", choice.id, choice.label, points);
                    }
                    None => {
                        let _ = writeln!(out, "  {}) {}", choice.id, choice.label);
                    }
                }
            }
            out.push_str("Type a number: ");
        }
        PromptMode::Text => {}
    }
    out
}

/// Translate a client answer into the canonical choice id of `prompt`.
///
/// Typed legacy answers such as `a` or `+2` are accepted and normalised, so
/// structured validation never changes the game's input rules.
pub fn validate_answer(prompt: &Prompt, value: &str) -> Result<String, String> {
    let candidate = trim(value);
    match prompt.mode {
        PromptMode::Text => Ok(candidate),
        PromptMode::Buttons => {
            let parsed = number(&candidate);
            if parsed >= 0 && (parsed as usize) < prompt.choices.len() {
                return Ok(prompt.choices[parsed as usize].id.clone());
            }
            canonical_id(prompt, &candidate)
                .ok_or_else(|| "That number is not one of the choices.".to_owned())
        }
        PromptMode::Cards => canonical_id(prompt, &candidate)
            .ok_or_else(|| "That card is not in your hand.".to_owned()),
    }
}

/// The structured `M` error text used when an answer fails validation.
pub fn invalid_answer_message(prompt: &Prompt) -> String {
    match prompt.mode {
        PromptMode::Cards => "That card is not in your hand.".to_owned(),
        PromptMode::Buttons => "That number is not one of the choices.".to_owned(),
        PromptMode::Text => "That answer is not valid.".to_owned(),
    }
}

fn canonical_id(prompt: &Prompt, value: &str) -> Option<String> {
    prompt
        .choices
        .iter()
        .find(|choice| choice.id.eq_ignore_ascii_case(value))
        .map(|choice| choice.id.clone())
}

impl Hello {
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"v\":");
        let _ = write!(out, "{}", self.v);
        out.push_str(",\"structured\":");
        out.push_str(if self.structured { "true" } else { "false" });
        out.push_str(",\"ui\":");
        escape_json(&self.ui, &mut out);
        out.push('}');
        out
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let value = JsonParser::new(text).parse()?;
        let object = as_object(&value)?;
        check_keys(object, &["v", "structured", "ui"])?;
        let v = as_i64(field(object, "v")?)?;
        if v != 1 {
            return Err("Unsupported hello version.".to_owned());
        }
        let structured = as_bool(field(object, "structured")?)?;
        if !structured {
            return Err("Hello is not structured.".to_owned());
        }
        let ui = as_string(field(object, "ui")?)?.to_owned();
        Ok(Self {
            v: v as u32,
            structured,
            ui,
        })
    }
}

impl Message {
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"kind\":\"message\",\"text\":");
        escape_json(&self.text, &mut out);
        out.push('}');
        out
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let value = JsonParser::new(text).parse()?;
        let object = as_object(&value)?;
        check_keys(object, &["kind", "text"])?;
        expect_kind(object, "message")?;
        Ok(Self {
            text: as_string(field(object, "text")?)?.to_owned(),
        })
    }
}

impl Choice {
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"id\":");
        escape_json(&self.id, &mut out);
        out.push_str(",\"label\":");
        escape_json(&self.label, &mut out);
        out.push_str(",\"attributes\":{");
        for (index, (key, value)) in self.attributes.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            escape_json(key, &mut out);
            out.push(':');
            escape_json(value, &mut out);
        }
        out.push_str("}}");
        out
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let value = JsonParser::new(text).parse()?;
        let object = as_object(&value)?;
        check_keys(object, &["id", "label", "attributes"])?;
        let id = as_string(field(object, "id")?)?.to_owned();
        if id.is_empty() {
            return Err("Choice id must not be empty.".to_owned());
        }
        let label = as_string(field(object, "label")?)?.to_owned();
        let attributes = as_object(field(object, "attributes")?)?
            .iter()
            .map(|(key, value)| as_string(value).map(|text| (key.clone(), text.to_owned())))
            .collect::<Result<Vec<_>, String>>()?;
        Ok(Self {
            id,
            label,
            attributes,
        })
    }
}

impl Prompt {
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"kind\":\"prompt\",\"id\":");
        escape_json(&self.id, &mut out);
        out.push_str(",\"title\":");
        escape_json(&self.title, &mut out);
        out.push_str(",\"mode\":");
        escape_json(self.mode.as_str(), &mut out);
        out.push_str(",\"choices\":[");
        for (index, choice) in self.choices.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            out.push_str(&choice.to_json());
        }
        out.push_str("],\"allowText\":");
        out.push_str(if self.allow_text { "true" } else { "false" });
        out.push('}');
        out
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let value = JsonParser::new(text).parse()?;
        let object = as_object(&value)?;
        check_keys(object, &["kind", "id", "title", "mode", "choices", "allowText"])?;
        expect_kind(object, "prompt")?;
        let id = as_string(field(object, "id")?)?.to_owned();
        if id.is_empty() {
            return Err("Prompt id must not be empty.".to_owned());
        }
        let title = as_string(field(object, "title")?)?.to_owned();
        let mode = PromptMode::from_str(as_string(field(object, "mode")?)?)
            .ok_or_else(|| "Unknown prompt mode.".to_owned())?;
        let choices = as_array(field(object, "choices")?)?
            .iter()
            .map(|value| {
                let encoded = encode_value(value);
                Choice::from_json(&encoded)
            })
            .collect::<Result<Vec<_>, String>>()?;
        let allow_text = as_bool(field(object, "allowText")?)?;
        Ok(Self {
            id,
            title,
            mode,
            choices,
            allow_text,
        })
    }
}

impl Answer {
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"id\":");
        escape_json(&self.id, &mut out);
        out.push_str(",\"value\":");
        escape_json(&self.value, &mut out);
        out.push('}');
        out
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let value = JsonParser::new(text).parse()?;
        let object = as_object(&value)?;
        check_keys(object, &["id", "value"])?;
        Ok(Self {
            id: as_string(field(object, "id")?)?.to_owned(),
            value: as_string(field(object, "value")?)?.to_owned(),
        })
    }
}

impl Finish {
    pub fn to_json(&self) -> String {
        let mut out = String::from("{\"kind\":\"finish\",\"text\":");
        escape_json(&self.text, &mut out);
        out.push('}');
        out
    }

    pub fn from_json(text: &str) -> Result<Self, String> {
        let value = JsonParser::new(text).parse()?;
        let object = as_object(&value)?;
        check_keys(object, &["kind", "text"])?;
        expect_kind(object, "finish")?;
        Ok(Self {
            text: as_string(field(object, "text")?)?.to_owned(),
        })
    }
}

// --- Minimal JSON reader/writer ------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
enum Json {
    Null,
    Bool(bool),
    Number(i64),
    String(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            pos: 0,
        }
    }

    fn parse(mut self) -> Result<Json, String> {
        self.whitespace();
        let value = self.value()?;
        self.whitespace();
        if self.pos != self.bytes.len() {
            return Err("Trailing data after JSON value.".to_owned());
        }
        Ok(value)
    }

    fn whitespace(&mut self) {
        while self.pos < self.bytes.len()
            && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n')
        {
            self.pos += 1;
        }
    }

    fn value(&mut self) -> Result<Json, String> {
        self.whitespace();
        let byte = *self
            .bytes
            .get(self.pos)
            .ok_or_else(|| "Unexpected end of JSON.".to_owned())?;
        match byte {
            b'n' => {
                self.literal(b"null")?;
                Ok(Json::Null)
            }
            b't' => {
                self.literal(b"true")?;
                Ok(Json::Bool(true))
            }
            b'f' => {
                self.literal(b"false")?;
                Ok(Json::Bool(false))
            }
            b'"' => Ok(Json::String(self.string()?)),
            b'[' => self.array(),
            b'{' => self.object(),
            b'-' | b'0'..=b'9' => self.number(),
            _ => Err("Unexpected JSON value.".to_owned()),
        }
    }

    fn literal(&mut self, expected: &[u8]) -> Result<(), String> {
        if self.bytes.get(self.pos..self.pos + expected.len()) == Some(expected) {
            self.pos += expected.len();
            Ok(())
        } else {
            Err("Invalid JSON literal.".to_owned())
        }
    }

    fn string(&mut self) -> Result<String, String> {
        if self.bytes.get(self.pos) != Some(&b'"') {
            return Err("Expected JSON string.".to_owned());
        }
        self.pos += 1;
        let mut out = String::new();
        loop {
            let byte = *self
                .bytes
                .get(self.pos)
                .ok_or_else(|| "Unterminated JSON string.".to_owned())?;
            self.pos += 1;
            match byte {
                b'"' => return Ok(out),
                b'\\' => {
                    let escape = *self
                        .bytes
                        .get(self.pos)
                        .ok_or_else(|| "Unterminated JSON escape.".to_owned())?;
                    self.pos += 1;
                    match escape {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000c}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            let first = self.hex4()?;
                            let code = if (0xd800..=0xdbff).contains(&first) {
                                if self.bytes.get(self.pos..self.pos + 2) != Some(&b"\\u"[..]) {
                                    return Err("Missing JSON low surrogate.".to_owned());
                                }
                                self.pos += 2;
                                let second = self.hex4()?;
                                if !(0xdc00..=0xdfff).contains(&second) {
                                    return Err("Invalid JSON low surrogate.".to_owned());
                                }
                                0x10000 + ((first - 0xd800) << 10) + (second - 0xdc00)
                            } else {
                                first
                            };
                            let character = char::from_u32(code)
                                .ok_or_else(|| "Invalid JSON unicode escape.".to_owned())?;
                            out.push(character);
                        }
                        _ => return Err("Invalid JSON escape.".to_owned()),
                    }
                }
                0x00..=0x1f => return Err("Control character in JSON string.".to_owned()),
                _ => {
                    let length = utf8_length(byte);
                    if length == 0 || self.pos - 1 + length > self.bytes.len() {
                        return Err("Invalid UTF-8 in JSON string.".to_owned());
                    }
                    let start = self.pos - 1;
                    let text = std::str::from_utf8(&self.bytes[start..start + length])
                        .map_err(|_| "Invalid UTF-8 in JSON string.".to_owned())?;
                    out.push_str(text);
                    self.pos = start + length;
                }
            }
        }
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let mut value = 0u32;
        for _ in 0..4 {
            let byte = *self
                .bytes
                .get(self.pos)
                .ok_or_else(|| "Truncated JSON unicode escape.".to_owned())?;
            self.pos += 1;
            let digit = match byte {
                b'0'..=b'9' => (byte - b'0') as u32,
                b'a'..=b'f' => (byte - b'a' + 10) as u32,
                b'A'..=b'F' => (byte - b'A' + 10) as u32,
                _ => return Err("Invalid JSON unicode escape.".to_owned()),
            };
            value = value * 16 + digit;
        }
        Ok(value)
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.pos;
        if self.bytes.get(self.pos) == Some(&b'-') {
            self.pos += 1;
        }
        let digits = self.pos;
        while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_digit() {
            self.pos += 1;
        }
        if self.pos == digits {
            return Err("Invalid JSON number.".to_owned());
        }
        let text = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|_| "Invalid JSON number.".to_owned())?;
        let value = text
            .parse::<i64>()
            .map_err(|_| "JSON number out of range.".to_owned())?;
        Ok(Json::Number(value))
    }

    fn array(&mut self) -> Result<Json, String> {
        self.pos += 1;
        let mut values = Vec::new();
        self.whitespace();
        if self.bytes.get(self.pos) == Some(&b']') {
            self.pos += 1;
            return Ok(Json::Array(values));
        }
        loop {
            values.push(self.value()?);
            self.whitespace();
            match self.bytes.get(self.pos) {
                Some(&b',') => self.pos += 1,
                Some(&b']') => {
                    self.pos += 1;
                    return Ok(Json::Array(values));
                }
                _ => return Err("Expected ',' or ']' in JSON array.".to_owned()),
            }
        }
    }

    fn object(&mut self) -> Result<Json, String> {
        self.pos += 1;
        let mut entries = Vec::new();
        self.whitespace();
        if self.bytes.get(self.pos) == Some(&b'}') {
            self.pos += 1;
            return Ok(Json::Object(entries));
        }
        loop {
            self.whitespace();
            let key = self.string()?;
            self.whitespace();
            if self.bytes.get(self.pos) != Some(&b':') {
                return Err("Expected ':' in JSON object.".to_owned());
            }
            self.pos += 1;
            let value = self.value()?;
            entries.push((key, value));
            self.whitespace();
            match self.bytes.get(self.pos) {
                Some(&b',') => self.pos += 1,
                Some(&b'}') => {
                    self.pos += 1;
                    return Ok(Json::Object(entries));
                }
                _ => return Err("Expected ',' or '}' in JSON object.".to_owned()),
            }
        }
    }
}

fn utf8_length(first: u8) -> usize {
    match first {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        _ => 0,
    }
}

fn escape_json(text: &str, out: &mut String) {
    out.push('"');
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000c}' => out.push_str("\\f"),
            value if (value as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", value as u32);
            }
            value => out.push(value),
        }
    }
    out.push('"');
}

fn encode_value(value: &Json) -> String {
    match value {
        Json::Null => "null".to_owned(),
        Json::Bool(true) => "true".to_owned(),
        Json::Bool(false) => "false".to_owned(),
        Json::Number(number) => number.to_string(),
        Json::String(text) => {
            let mut out = String::new();
            escape_json(text, &mut out);
            out
        }
        Json::Array(values) => {
            let mut out = String::from("[");
            for (index, value) in values.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&encode_value(value));
            }
            out.push(']');
            out
        }
        Json::Object(entries) => {
            let mut out = String::from("{");
            for (index, (key, value)) in entries.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                escape_json(key, &mut out);
                out.push(':');
                out.push_str(&encode_value(value));
            }
            out.push('}');
            out
        }
    }
}

fn as_object(value: &Json) -> Result<&Vec<(String, Json)>, String> {
    match value {
        Json::Object(entries) => Ok(entries),
        _ => Err("Expected JSON object.".to_owned()),
    }
}

fn as_array(value: &Json) -> Result<&Vec<Json>, String> {
    match value {
        Json::Array(values) => Ok(values),
        _ => Err("Expected JSON array.".to_owned()),
    }
}

fn field<'a>(object: &'a [(String, Json)], key: &str) -> Result<&'a Json, String> {
    object
        .iter()
        .find(|(name, _)| name.as_str() == key)
        .map(|(_, value)| value)
        .ok_or_else(|| format!("Missing JSON field '{}'.", key))
}

fn check_keys(object: &[(String, Json)], allowed: &[&str]) -> Result<(), String> {
    for (key, _) in object {
        if !allowed.iter().any(|name| *name == key.as_str()) {
            return Err(format!("Unexpected JSON field '{}'.", key));
        }
    }
    Ok(())
}

fn expect_kind(object: &[(String, Json)], expected: &str) -> Result<(), String> {
    let kind = as_string(field(object, "kind")?)?;
    if kind == expected {
        Ok(())
    } else {
        Err(format!("Expected kind '{}'.", expected))
    }
}

fn as_string(value: &Json) -> Result<&str, String> {
    match value {
        Json::String(text) => Ok(text),
        _ => Err("Expected JSON string.".to_owned()),
    }
}

fn as_bool(value: &Json) -> Result<bool, String> {
    match value {
        Json::Bool(value) => Ok(*value),
        _ => Err("Expected JSON boolean.".to_owned()),
    }
}

fn as_i64(value: &Json) -> Result<i64, String> {
    match value {
        Json::Number(value) => Ok(*value),
        _ => Err("Expected JSON integer.".to_owned()),
    }
}
