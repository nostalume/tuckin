//! A patch locates owned bytes in the original target and supplies their desired contents.
//! All edits are planned before one splice. Applying the result again must require no edits.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::ops::Range;

use crate::content::Block;
use crate::diag::{Code, Diag, Error};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinePrefix(String);

impl LinePrefix {
    pub fn new(text: String) -> Result<Self, &'static str> {
        if text.is_empty() || text.starts_with([' ', '\t']) || !single_line(text.as_bytes()) {
            return Err("a line prefix must be nonempty, unindented and contain no CR or LF");
        }
        Ok(Self(text))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Boundary {
    Text(String),
    Line(LinePrefix),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Bounds {
    pub after: Option<Boundary>,
    pub before: Option<Boundary>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Selector {
    Range(Bounds),
    Line { prefix: LinePrefix, bounds: Bounds, insert_before: Option<LinePrefix> },
}

impl Selector {
    /// The selected body must preserve its line shape without changing literal bytes.
    pub(crate) fn prepare_body<'a>(
        &self,
        body: Cow<'a, [u8]>,
    ) -> Result<Cow<'a, [u8]>, &'static str> {
        match self {
            Self::Line { .. } if !single_line(&body) => {
                return Err(
                    "a line body cannot contain CR or LF; use a range patch for multiline text",
                );
            }
            Self::Range(Bounds { after, before: Some(Boundary::Line(_)) }) => {
                let starts_line = match after {
                    None | Some(Boundary::Line(_)) => true,
                    Some(Boundary::Text(text)) => text.ends_with('\n'),
                };
                if !body.ends_with(b"\n") && (!body.is_empty() || !starts_line) {
                    return Err(
                        "the body before before_line must end with LF; an empty body also needs a left boundary at a line start",
                    );
                }
            }
            _ => {}
        }
        Ok(body)
    }
}

struct Target<'a> {
    bytes: &'a [u8],
    starts: OnceCell<Vec<usize>>,
}

impl<'a> Target<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, starts: OnceCell::new() }
    }

    fn starts(&self) -> &[usize] {
        self.starts.get_or_init(|| {
            std::iter::once(0)
                .chain(
                    self.bytes.iter().enumerate().filter(|&(_, &b)| b == b'\n').map(|(i, _)| i + 1),
                )
                .collect()
        })
    }

    fn line(&self, index: usize) -> Line<'a> {
        let start = self.starts()[index];
        let end = self.starts().get(index + 1).copied().unwrap_or(self.bytes.len());
        let raw = &self.bytes[start..end];
        let text = raw.strip_suffix(b"\r\n").or_else(|| raw.strip_suffix(b"\n")).unwrap_or(raw);
        let indent = text.iter().take_while(|&&b| matches!(b, b' ' | b'\t')).count();
        Line { start, raw, text, indent }
    }

    fn boundary(
        &self,
        spell: &str,
        block: &Block,
        boundary: &Boundary,
        after: bool,
        low: usize,
        guards: &mut Vec<Range<usize>>,
    ) -> Result<usize, Diag> {
        let side = if after { "after" } else { "before" };
        match boundary {
            Boundary::Text(text) => {
                let needle = text.as_bytes();
                let mut hits = self.bytes[low..]
                    .windows(needle.len())
                    .enumerate()
                    .filter(|&(_, part)| part[0] == needle[0] && part == needle);
                let range = match (hits.next(), hits.next()) {
                    (Some((i, _)), None) => low + i..low + i + needle.len(),
                    (None, _) => {
                        return Err(location_error(
                            spell,
                            block,
                            &format!("no {side} boundary matches"),
                        ));
                    }
                    _ => {
                        return Err(location_error(
                            spell,
                            block,
                            &format!("more than one {side} boundary matches"),
                        ));
                    }
                };
                let position = if after { range.end } else { range.start };
                guards.push(range);
                Ok(position)
            }
            Boundary::Line(prefix) => {
                let first = self.starts().partition_point(|&pos| pos < low);
                let mut found = None;
                for index in first..self.starts().len() {
                    let line = self.line(index);
                    if line.text[line.indent..].starts_with(prefix.as_str().as_bytes()) {
                        if let Some(previous) = found {
                            return Err(location_error(
                                spell,
                                block,
                                &format!(
                                    "{side}_line matches lines {} and {}",
                                    previous + 1,
                                    index + 1,
                                ),
                            ));
                        }
                        found = Some(index);
                    }
                }
                let index = found.ok_or_else(|| {
                    location_error(spell, block, &format!("no {side}_line boundary matches"))
                })?;
                let line = self.line(index);
                let prefix_start = line.start + line.indent;
                guards.push(prefix_start..prefix_start + prefix.as_str().len());
                if after {
                    if line.ending().is_empty() {
                        return Err(location_error(
                            spell,
                            block,
                            "after_line needs a line ending; add one after the marker",
                        ));
                    }
                    guards.push(line.start + line.text.len()..line.start + line.raw.len());
                }
                Ok(line.start + if after { line.raw.len() } else { 0 })
            }
        }
    }

    fn bounds(
        &self,
        spell: &str,
        block: &Block,
        bounds: &Bounds,
    ) -> Result<(Range<usize>, Vec<Range<usize>>), Diag> {
        let mut guards = Vec::with_capacity(4);
        let start = match &bounds.after {
            Some(edge) => self.boundary(spell, block, edge, true, 0, &mut guards)?,
            None => 0,
        };
        let end = match &bounds.before {
            Some(edge) => self.boundary(spell, block, edge, false, start, &mut guards)?,
            None => self.bytes.len(),
        };
        Ok((start..end, guards))
    }
}

struct Line<'a> {
    start: usize,
    raw: &'a [u8],
    text: &'a [u8],
    indent: usize,
}

impl<'a> Line<'a> {
    fn ending(&self) -> &'a [u8] {
        &self.raw[self.text.len()..]
    }
}

enum Site<'a> {
    Existing(Range<usize>),
    EmptyRange(usize),
    MissingLine { at: usize, indent: &'a [u8], prefix: &'a [u8], ending: &'a [u8] },
}

impl Site<'_> {
    fn range(&self) -> Range<usize> {
        match self {
            Self::Existing(range) => range.clone(),
            Self::EmptyRange(at) | Self::MissingLine { at, .. } => *at..*at,
        }
    }

    fn overwrite_basis<'a>(&self, target: &'a [u8]) -> Option<&'a [u8]> {
        match self {
            Self::Existing(range) => Some(&target[range.clone()]),
            _ => None,
        }
    }

    fn capture<'a>(&self, target: &'a [u8]) -> Option<&'a [u8]> {
        match self {
            Self::MissingLine { .. } => None,
            _ => Some(&target[self.range()]),
        }
    }

    fn append(&self, body: &[u8], out: &mut Vec<u8>) {
        if let Self::MissingLine { indent, prefix, ending, .. } = self {
            for bytes in [*indent, *prefix, body, *ending] {
                out.extend_from_slice(bytes);
            }
        } else {
            out.extend_from_slice(body);
        }
    }
}

struct Location<'a> {
    site: Site<'a>,
    guards: Vec<Range<usize>>,
}

/// Rebuilding a document consumes its fixed prefix once; writes still own only the value.
pub(crate) struct Located {
    pub(crate) value: Range<usize>,
    pub(crate) extent: Range<usize>,
}

struct PreparedPatch<'a> {
    block: &'a Block,
    body: Cow<'a, [u8]>,
}

struct Edit<'a> {
    block: &'a Block,
    location: Location<'a>,
    body: &'a [u8],
}

pub(crate) fn patched_bytes<'a>(
    spell: &str,
    blocks: &'a [Block],
    target: &[u8],
    mut open: impl FnMut(&'a Block) -> Result<Cow<'a, [u8]>, Diag>,
    mut compare: impl FnMut(&Block, Option<&[u8]>, &[u8]),
) -> Result<Vec<u8>, Error> {
    let mut prepared = Vec::with_capacity(blocks.len());
    let mut errors = Vec::new();
    for block in blocks.iter().filter(|block| block.role == crate::content::Role::Patch) {
        match open(block).and_then(|body| {
            block.selector.prepare_body(body).map_err(|reason| body_error(spell, block, reason))
        }) {
            Ok(body) => prepared.push(PreparedPatch { block, body }),
            Err(error) => errors.push(error),
        }
    }
    if !errors.is_empty() {
        return Err(Error::collected(errors));
    }
    let edits = plan_edits(spell, &prepared, &Target::new(target))?;
    for edit in &edits {
        compare(edit.block, edit.location.site.overwrite_basis(target), edit.body);
    }
    if edits.iter().all(|edit| !edit.changes(target)) {
        return Ok(target.to_vec());
    }
    let expected = splice_edits(&edits, target);
    let next = plan_edits(spell, &prepared, &Target::new(&expected))?;
    if let Some(edit) = next.iter().find(|edit| edit.changes(&expected)) {
        return Err(location_error(spell, edit.block, "the output requires another edit").into());
    }
    Ok(expected)
}

fn plan_edits<'a>(
    spell: &str,
    prepared: &'a [PreparedPatch<'_>],
    target: &Target<'a>,
) -> Result<Vec<Edit<'a>>, Error> {
    let mut errors = Vec::new();
    let mut edits = Vec::with_capacity(prepared.len());
    for patch in prepared {
        match locate_patch(spell, patch.block, target) {
            Ok(location) => edits.push(Edit { block: patch.block, location, body: &patch.body }),
            Err(error) => errors.push(error),
        }
    }
    if !errors.is_empty() {
        return Err(Error::collected(errors));
    }
    check_edits(spell, &mut edits)?;
    Ok(edits)
}

/// Both deployment and collection use the same locator. Collection needs existing bytes.
pub(crate) fn collect_ranges<'a>(
    spell: &str,
    blocks: impl Iterator<Item = &'a Block>,
    target: &[u8],
    selected: &[usize],
) -> Result<Vec<Range<usize>>, Diag> {
    Ok(collect_locations(spell, blocks, target, selected)?
        .into_iter()
        .map(|site| site.value)
        .collect())
}

pub(crate) fn collect_locations<'a>(
    spell: &str,
    blocks: impl Iterator<Item = &'a Block>,
    target: &[u8],
    selected: &[usize],
) -> Result<Vec<Located>, Diag> {
    let input = Target::new(target);
    let mut edits = blocks
        .map(|block| {
            let location = locate_patch(spell, block, &input)?;
            if (selected.is_empty() || selected.contains(&block.index))
                && location.site.capture(target).is_none()
            {
                return Err(location_error(
                    spell,
                    block,
                    "the selected line is missing; apply to insert it before collecting",
                ));
            }
            Ok(Edit { block, location, body: &[] })
        })
        .collect::<Result<Vec<_>, Diag>>()?;
    check_edits(spell, &mut edits)?;
    edits.sort_unstable_by_key(|edit| edit.block.index);
    Ok(edits
        .into_iter()
        .map(|edit| {
            let value = edit.location.site.range();
            let extent = match &edit.block.selector {
                Selector::Line { prefix, .. }
                    if matches!(edit.location.site, Site::Existing(_)) =>
                {
                    value.start - prefix.as_str().len()..value.end
                }
                _ => value.clone(),
            };
            Located { value, extent }
        })
        .collect())
}

pub(crate) fn single_line(bytes: &[u8]) -> bool {
    !bytes.iter().any(|byte| matches!(byte, b'\r' | b'\n'))
}

fn locate_patch<'a>(
    spell: &str,
    block: &'a Block,
    target: &Target<'a>,
) -> Result<Location<'a>, Diag> {
    let (scope, mut guards) = match &block.selector {
        Selector::Range(bounds) => {
            let (range, guards) = target.bounds(spell, block, bounds)?;
            let site = if range.is_empty() {
                Site::EmptyRange(range.start)
            } else {
                Site::Existing(range)
            };
            return Ok(Location { site, guards });
        }
        Selector::Line { bounds, .. } => target.bounds(spell, block, bounds)?,
    };
    if target.starts().binary_search(&scope.start).is_err()
        || (scope.end != target.bytes.len() && target.starts().binary_search(&scope.end).is_err())
    {
        return Err(location_error(
            spell,
            block,
            "line scope must contain whole lines; use after_line and before_line",
        ));
    }
    let Selector::Line { prefix, insert_before, .. } = &block.selector else { unreachable!() };
    let prefix = prefix.as_str().as_bytes();
    let first = target.starts().partition_point(|&pos| pos < scope.start);
    let last = target.starts().partition_point(|&pos| pos < scope.end);
    let mut found = None;
    let mut anchor = None;
    let mut ambiguous_anchor = false;
    let mut other_spelling = false;
    for index in first..last {
        let line = target.line(index);
        let rest = &line.text[line.indent..];
        if rest.starts_with(prefix) {
            if found.replace(index).is_some() {
                return Err(location_error(
                    spell,
                    block,
                    "more than one line starts with the prefix",
                ));
            }
        } else if rest.windows(prefix.len()).any(|part| part == prefix) {
            other_spelling = true;
        }
        if insert_before.as_ref().is_some_and(|before| rest.starts_with(before.as_str().as_bytes()))
        {
            ambiguous_anchor |= anchor.replace(index).is_some();
        }
    }
    if let Some(index) = found {
        let line = target.line(index);
        let at = line.start + line.indent + prefix.len();
        guards.push(line.start..at);
        return Ok(Location { site: Site::Existing(at..line.start + line.text.len()), guards });
    }
    if other_spelling {
        return Err(location_error(
            spell,
            block,
            "the prefix occurs inside a line instead of at its start",
        ));
    }
    let index = anchor.filter(|_| !ambiguous_anchor).ok_or_else(|| {
        location_error(
            spell,
            block,
            if ambiguous_anchor {
                "the insertion anchor matches more than one line"
            } else {
                "the line is missing and there is no matching insertion anchor"
            },
        )
    })?;
    let line = target.line(index);
    let ending = if line.ending().is_empty() {
        if target.line(0).ending() == b"\r\n" { b"\r\n".as_slice() } else { b"\n".as_slice() }
    } else {
        line.ending()
    };
    let anchor_len = insert_before.as_ref().expect("an anchor was found").as_str().len();
    guards.push(line.start..line.start + line.indent + anchor_len);
    Ok(Location {
        site: Site::MissingLine {
            at: line.start,
            indent: &line.raw[..line.indent],
            prefix,
            ending,
        },
        guards,
    })
}

fn check_edits(spell: &str, edits: &mut [Edit<'_>]) -> Result<(), Diag> {
    edits.sort_unstable_by_key(|edit| {
        let range = edit.location.site.range();
        (range.start, range.end, edit.block.index)
    });
    for pair in edits.windows(2) {
        let [a, b] = pair else { unreachable!() };
        let left = a.location.site.range();
        let right = b.location.site.range();
        if right.start < left.end
            || (left == right
                && (!matches!(a.location.site, Site::MissingLine { .. })
                    || !matches!(b.location.site, Site::MissingLine { .. })))
        {
            return Err(location_error(
                spell,
                b.block,
                &format!("its edit overlaps block {}", a.block.index),
            ));
        }
    }
    for edit in edits.iter() {
        for guard in &edit.location.guards {
            let index =
                edits.partition_point(|other| other.location.site.range().end <= guard.start);
            if edits[index..]
                .iter()
                .take_while(|other| other.location.site.range().start < guard.end)
                .any(|other| affects(&other.location.site.range(), guard))
            {
                return Err(location_error(
                    spell,
                    edit.block,
                    "an edit intersects a retained boundary",
                ));
            }
        }
    }
    Ok(())
}

fn affects(edit: &Range<usize>, guard: &Range<usize>) -> bool {
    if edit.is_empty() {
        guard.start < edit.start && edit.start < guard.end
    } else {
        edit.start < guard.end && guard.start < edit.end
    }
}

impl Edit<'_> {
    fn changes(&self, target: &[u8]) -> bool {
        matches!(self.location.site, Site::MissingLine { .. })
            || target[self.location.site.range()] != *self.body
    }
}

fn splice_edits(edits: &[Edit<'_>], target: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(target.len());
    let mut cursor = 0;
    for edit in edits {
        let range = edit.location.site.range();
        out.extend_from_slice(&target[cursor..range.start]);
        edit.location.site.append(edit.body, &mut out);
        cursor = range.end;
    }
    out.extend_from_slice(&target[cursor..]);
    out
}

pub(crate) fn body_error(spell: &str, block: &Block, reason: &str) -> Diag {
    Diag::new(Code::R1, spell)
        .missing(format!("a representable body for {}", block.label()))
        .current(reason)
        .why("the replacement must preserve its selected line boundaries")
        .fix("use a range for multiline text; keep a final newline before a before_line marker")
}

fn location_error(spell: &str, block: &Block, current: &str) -> Diag {
    Diag::new(Code::Pa1, spell)
        .missing(format!("one stable location for {}", block.label()))
        .current(current)
        .why("the complete edit must stay within a uniquely identified part of the target")
        .fix("use unique boundaries or a distinct line prefix within a narrower scope")
}

pub(crate) fn missing_target(spell: &str, target: &str, _: &[Block]) -> Diag {
    Diag::new(Code::Pa1, spell)
        .missing("an existing file to patch")
        .current(format!("{target} does not exist"))
        .why("patches edit an existing text layout")
        .fix("create the initial target file before applying its patches")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::content::{SourceLayout, source_layout};

    fn blocks(source: &str) -> Vec<Block> {
        let SourceLayout::Fragments(blocks) = source_layout("home/a", source.as_bytes()).unwrap()
        else {
            panic!("expected patches");
        };
        blocks.into_iter().map(|patch| patch.block).collect()
    }

    fn apply(blocks: &[Block], target: &[u8]) -> Result<Vec<u8>, Error> {
        patched_bytes(
            "home/a",
            blocks,
            target,
            |block| Ok(Cow::Borrowed(&block.body)),
            |_, _, _| {},
        )
    }

    fn diagnostic(error: Error) -> Diag {
        let mut errors = error.into_diags().unwrap();
        assert_eq!(errors.len(), 1);
        errors.pop().unwrap()
    }

    #[test]
    fn range_bodies_preserve_mixed_boundaries_across_line_layouts() {
        let mut accepted = 0;
        let mut refused = 0;
        for ending in ["\n", "\r\n"] {
            for indent in ["", " ", "\t", " \t "] {
                let target = format!("BEGIN{ending}{indent}AoldZ{ending}END{ending}");
                let lowers = [
                    None,
                    Some(Boundary::Line(LinePrefix::new("BEGIN".into()).unwrap())),
                    Some(Boundary::Text("A".into())),
                    Some(Boundary::Text(format!("BEGIN{ending}"))),
                ];
                let uppers = [
                    None,
                    Some(Boundary::Line(LinePrefix::new("END".into()).unwrap())),
                    Some(Boundary::Text("Z".into())),
                    Some(Boundary::Text("END".into())),
                ];
                for after in &lowers {
                    for before in &uppers {
                        if after.is_none() && before.is_none() {
                            continue;
                        }
                        for body in ["", "x", "x\n", "x\r\n", "\n", "one\ntwo\n"] {
                            let block = Block {
                                role: crate::content::Role::Patch,
                                index: 1,
                                name: None,
                                selector: Selector::Range(Bounds {
                                    after: after.clone(),
                                    before: before.clone(),
                                }),
                                body: body.as_bytes().to_vec(),
                                seal: None,
                            };
                            let blocks = [block];
                            match apply(&blocks, target.as_bytes()) {
                                Ok(output) => {
                                    assert_eq!(apply(&blocks, &output).unwrap(), output);
                                    accepted += 1;
                                }
                                Err(error) => {
                                    assert_eq!(diagnostic(error).code(), Code::R1);
                                    refused += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        assert_eq!((accepted, refused), (680, 40));
    }

    #[test]
    fn scoped_lines_ignore_indentation_and_keep_unmanaged_contents() {
        let blocks = blocks(concat!(
            "{{#patch prefix=\"tabs=\" before_line=\"[python]\"}}true{{/patch}}\n",
            "{{#patch prefix=\"tabs=\" after_line=\"[python]\" before_line=\"[end]\"}}false{{/patch}}",
        ));
        for ending in ["\n", "\r\n"] {
            for indent in ["", "    ", "\t", " \t"] {
                let target = format!(
                    "tabs=old{ending}[python]{ending}{indent}tabs=old{ending}local=42{ending}[end]"
                );
                let wanted = format!(
                    "tabs=true{ending}[python]{ending}{indent}tabs=false{ending}local=42{ending}[end]"
                );
                let output = apply(&blocks, target.as_bytes()).unwrap();
                assert_eq!(output, wanted.as_bytes());
                assert_eq!(apply(&blocks, &output).unwrap(), output);
            }
        }
    }

    #[test]
    fn empty_field_empty_range_and_missing_line_have_distinct_authority() {
        for (source, target, existing, collectible) in [
            (r#"{{#patch prefix="x="}}new{{/patch}}"#, "x=\n", Some(&b""[..]), true),
            (r#"{{#patch after="<" before=">"}}new{{/patch}}"#, "<>", None, true),
            (r#"{{#patch prefix="x=" insert_before="y="}}new{{/patch}}"#, "y=\n", None, false),
        ] {
            let blocks = blocks(source);
            let mut observed = Vec::new();
            patched_bytes(
                "home/a",
                &blocks,
                target.as_bytes(),
                |block| Ok(Cow::Borrowed(&block.body)),
                |_, current, _| observed.push(current.map(<[u8]>::to_vec)),
            )
            .unwrap();
            assert_eq!(observed, vec![existing.map(<[u8]>::to_vec)]);
            assert_eq!(
                collect_ranges("home/a", blocks.iter(), target.as_bytes(), &[1]).is_ok(),
                collectible
            );
        }
    }

    #[test]
    fn marker_suffixes_can_be_updated_without_destroying_their_line_boundaries() {
        let patches = blocks(concat!(
            "{{#patch after_line=\"START:\" before_line=\"END:\"}}\nnew\n{{/patch}}\n",
            "{{#patch prefix=\"START:\"}}left{{/patch}}\n",
            "{{#patch prefix=\"END:\"}}right{{/patch}}",
        ));
        assert_eq!(
            apply(&patches, b"START:old\nold\nEND:old\n").unwrap(),
            b"START:left\nnew\nEND:right\n"
        );
        let destroying = patches
            .iter()
            .take(1)
            .cloned()
            .chain(blocks(r#"{{#patch after="START:" before="old\nEND:"}}{{/patch}}"#))
            .collect::<Vec<_>>();
        assert!(apply(&destroying, b"START:old\nold\nEND:old\n").is_err());
    }

    #[test]
    fn same_position_line_insertions_keep_order_but_duplicate_range_owners_fail() {
        let lines = blocks(concat!(
            "{{#patch prefix=\"x=\" insert_before=\"local=\"}}1{{/patch}}\n",
            "{{#patch prefix=\"y=\" insert_before=\"local=\"}}2{{/patch}}",
        ));
        assert_eq!(apply(&lines, b"\tlocal=42\r\n").unwrap(), b"\tx=1\r\n\ty=2\r\n\tlocal=42\r\n");
        let ranges = blocks(concat!(
            "{{#patch after_line=\"START\" before_line=\"END\"}}\na\n{{/patch}}\n",
            "{{#patch after_line=\"START\" before_line=\"END\"}}\nb\n{{/patch}}",
        ));
        assert!(apply(&ranges, b"START\nEND\n").is_err());
    }

    #[test]
    fn invalid_selectors_are_rejected_without_guessing_another_ownership_mode() {
        for source in [
            r#"{{#patch "between" after="A" before="B"}}x{{/patch}}"#,
            r#"{{#patch "lines" after_line="A" before_line="B"}}x{{/patch}}"#,
            r#"{{#patch "range"}}x{{/patch}}"#,
            r#"{{#patch name="missing-selector"}}x{{/patch}}"#,
            r#"{{#patch after="A" after_line="A"}}x{{/patch}}"#,
            r#"{{#patch before="B" before_line="B"}}x{{/patch}}"#,
            r#"{{#patch insert_before="B"}}x{{/patch}}"#,
            r#"{{#patch before_line="\tB"}}x{{/patch}}"#,
            r#"{{#patch after_line="A\n"}}x{{/patch}}"#,
        ] {
            let error = diagnostic(
                source_layout("home/a", source.as_bytes()).err().expect("invalid selector"),
            );
            assert!(error.to_string().contains("E-R1"), "{source}: {error}");
        }
    }

    #[test]
    fn line_boundaries_refuse_missing_ambiguous_and_unterminated_markers() {
        let range = blocks(
            "{{#patch name=\"group\" after_line=\"START\" before_line=\"END\"}}\nx\n{{/patch}}",
        );
        for target in
            ["START", "START\nx\n", "START\nSTART\nEND\n", "END\nSTART\nx\n", "START\nEND\nEND\n"]
        {
            let error = diagnostic(apply(&range, target.as_bytes()).unwrap_err()).to_string();
            assert!(error.contains("E-PA1") && error.contains("group"), "{error}");
        }
        assert_eq!(apply(&range, b"START\nold\nEND").unwrap(), b"START\nx\nEND");
        let duplicate =
            blocks("{{#patch after_line=\"START\" before_line=\"END\"}}\nEND\n{{/patch}}");
        assert!(apply(&duplicate, b"START\nold\nEND\n").is_err());
    }
}
