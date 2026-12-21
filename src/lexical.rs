//! The reader supplies the scope before each tag. Literal context and capture use the same
//! opening rule. Only active tags need checks for trimming and repeated keys, which the
//! template parser would otherwise discard.

use std::collections::HashSet;

use crate::content::forbidden;
use crate::diag::Error;

/// One active tag shared by source admission and private editor slicing.
#[derive(Clone)]
pub(crate) struct Tag {
    /// Index of the opening `{`.
    pub open: usize,
    /// Index of the first closing `}`, so the inner text is `open + 2 .. close`.
    pub close: usize,
    /// The first `~` outside a quoted string. Only `check` cares.
    pub tilde: Option<usize>,
}

impl Tag {
    pub fn inner<'a>(&self, source: &'a [u8]) -> &'a [u8] {
        &source[self.open + 2..self.close]
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Scope {
    Template,
    Context,
    Seal,
}

impl Scope {
    /// The bytes after a potential opening pair. A foreign expression has no closing
    /// delimiter here: it cannot hide a subsequent declaration, even on the same line.
    pub(crate) fn recognizes(self, inner: &[u8]) -> bool {
        match self {
            Self::Template => true,
            Self::Context => {
                inner.starts_with(b"!")
                    || matches!(block_name(inner), Some((_, b"patch" | b"record" | b"seal", _)))
            }
            Self::Seal => matches!(block_name(inner), Some((_, b"seal", _))),
        }
    }
}

pub(crate) fn block_name(inner: &[u8]) -> Option<(bool, &[u8], &[u8])> {
    let mut cursor = skip_air(inner, 0);
    let opening = match inner.get(cursor)? {
        b'#' => true,
        b'/' => false,
        _ => return None,
    };
    cursor = skip_air(inner, cursor + 1);
    let start = cursor;
    while inner.get(cursor).is_some_and(|&byte| is_name(byte)) {
        cursor += 1;
    }
    Some((opening, &inner[start..cursor], &inner[skip_air(inner, cursor)..]))
}

fn skip_air(inner: &[u8], mut cursor: usize) -> usize {
    while inner.get(cursor).is_some_and(|&byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | b'~'))
    {
        cursor += 1;
    }
    cursor
}

pub(crate) struct Cursor<'a> {
    source: &'a [u8],
    offset: usize,
}

impl<'a> Cursor<'a> {
    pub(crate) fn new(source: &'a [u8]) -> Self {
        Self { source, offset: 0 }
    }

    pub(crate) fn next_tag(&mut self, scope: Scope) -> Option<Tag> {
        let source = self.source;
        while self.offset + 1 < source.len() {
            let open = self.offset;
            if !source[open..].starts_with(b"{{") {
                self.offset += 1;
                continue;
            }
            if backslashes_before(source, open) % 2 == 1 {
                self.offset += 2;
                continue;
            }
            // A literal final '{' can touch a fragment's closing tag. Only the
            // closing declaration may take precedence over a triple opening here.
            let inner = &source[open + 2..];
            let adjacent_close = inner
                .strip_prefix(b"{")
                .and_then(block_name)
                .is_some_and(|(opening, name, _)| !opening && matches!(name, b"patch" | b"record"));
            if adjacent_close || !scope.recognizes(inner) {
                self.offset += 1;
                continue;
            }
            let (close, tilde) = if source.get(open + 2) == Some(&b'!') {
                (skip_comment(source, open)? - 2, None)
            } else {
                scan_tag(source, open)?
            };
            self.offset = close + 2;
            return Some(Tag { open, close, tilde });
        }
        None
    }
}

pub(crate) fn check(spell: &str, source: &[u8], tag: &Tag) -> Result<(), Error> {
    if let Some(tilde) = tag.tilde {
        let at = line_column(source, tilde);
        return Err(forbidden(
            spell,
            at,
            "a tag without `~`",
            "`~` is a second byte-moving knob; metadata line endings already define the bytes",
            "remove `~`, and put the tag on its own line if whitespace must move",
        ));
    }
    if let Some(keys) = patch_keys(tag.inner(source)) {
        let mut seen = HashSet::new();
        for key in keys {
            if seen.contains(&key) {
                let at = line_column(source, tag.open);
                return Err(forbidden(
                    spell,
                    at,
                    format!("`{key}` at most once"),
                    "a repeated argument has two values; the engine would keep one silently",
                    "keep one value and remove the other",
                ));
            }
            seen.insert(key);
        }
    }
    Ok(())
}

fn backslashes_before(source: &[u8], index: usize) -> usize {
    source[..index].iter().rev().take_while(|&&byte| byte == b'\\').count()
}

/// Index just past the comment that starts at `index`, which is `{{!`.
fn skip_comment(source: &[u8], index: usize) -> Option<usize> {
    let long = source[index..].starts_with(b"{{!--");
    let (needle, from) = if long { (&b"--}}"[..], index + 5) } else { (&b"}}"[..], index + 3) };
    source[from..]
        .windows(needle.len())
        .position(|window| window == needle)
        .map(|offset| from + offset + needle.len())
}

/// The index of the `}}` that closes the tag starting at `index`, plus the first `~` outside a
/// quoted string. One quote character is either `"` or `'`; a backslash inside quotes escapes
/// the next byte, which is the JSON rule the engine's own parameters use.
fn scan_tag(source: &[u8], index: usize) -> Option<(usize, Option<usize>)> {
    let mut quote = None;
    let mut tilde = None;
    let mut cursor = index + 2;
    while cursor + 1 < source.len() {
        let byte = source[cursor];
        match quote {
            Some(active) => {
                if byte == b'\\' {
                    cursor += 2;
                } else {
                    if byte == active {
                        quote = None;
                    }
                    cursor += 1;
                }
            }
            None => {
                if byte == b'"' || byte == b'\'' {
                    quote = Some(byte);
                } else if byte == b'~' {
                    tilde.get_or_insert(cursor);
                } else if byte == b'}' && source[cursor + 1] == b'}' {
                    return Some((cursor, tilde));
                }
                cursor += 1;
            }
        }
    }
    None
}

/// The hash keys of a `{{#patch ...}}` tag, in source order. Returns `None` for any other tag;
/// the caller only asks about duplicates, so positional parameters and values need no names.
fn patch_keys(inner: &[u8]) -> Option<Vec<String>> {
    let (true, b"patch" | b"record", inner) = block_name(inner)? else { return None };
    let mut cursor = 0;
    let mut keys = Vec::new();
    loop {
        cursor = skip_space(inner, cursor);
        if cursor >= inner.len() {
            return Some(keys);
        }
        if inner[cursor] == b'~' {
            cursor += 1;
            continue;
        }
        let token_start = cursor;
        while inner.get(cursor).is_some_and(|&byte| is_name(byte)) {
            cursor += 1;
        }
        if cursor == token_start {
            cursor += 1;
            continue;
        }
        let token = inner[token_start..cursor].to_vec();
        let after_token = cursor;
        cursor = skip_space(inner, cursor);
        if inner.get(cursor) != Some(&b'=') {
            cursor = after_token;
            continue;
        }
        cursor = skip_space(inner, cursor + 1);
        cursor = skip_value(inner, cursor);
        keys.push(String::from_utf8(token).expect("a name is ASCII"));
    }
}

fn skip_value(inner: &[u8], mut cursor: usize) -> usize {
    match inner.get(cursor) {
        Some(b'"') | Some(b'\'') => {
            let quote = inner[cursor];
            cursor += 1;
            while cursor < inner.len() {
                if inner[cursor] == b'\\' {
                    cursor += 2;
                } else if inner[cursor] == quote {
                    return cursor + 1;
                } else {
                    cursor += 1;
                }
            }
            cursor
        }
        Some(b'(') => {
            cursor += 1;
            while cursor < inner.len() && inner[cursor] != b')' {
                cursor += 1;
            }
            cursor + 1
        }
        _ => {
            while inner.get(cursor).is_some_and(|&byte| {
                byte != b' ' && byte != b'\t' && byte != b'\n' && byte != b'\r' && byte != b'~'
            }) {
                cursor += 1;
            }
            cursor
        }
    }
}

fn skip_space(inner: &[u8], mut cursor: usize) -> usize {
    while inner.get(cursor).is_some_and(|&byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r')) {
        cursor += 1;
    }
    cursor
}

fn is_name(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
}

fn line_column(source: &[u8], offset: usize) -> (usize, usize) {
    let line = source[..offset].iter().filter(|&&byte| byte == b'\n').count() + 1;
    let column = source[..offset]
        .iter()
        .rposition(|&byte| byte == b'\n')
        .map_or(offset + 1, |newline| offset - newline);
    (line, column)
}
