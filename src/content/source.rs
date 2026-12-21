//! Admission keeps literal context, source spans and located values in one layout.

use super::*;
use crate::lexical::Tag;
use handlebars::template::TemplateMapping;

struct Reader<'a> {
    spell: &'a str,
    source: &'a [u8],
    tags: Vec<Tag>,
    pairs: Vec<Option<usize>>,
    mapping: TemplateMapping,
}

pub(super) fn layout(spell: &str, source: &[u8]) -> Result<SourceLayout, Error> {
    if std::str::from_utf8(source).is_err() || !source.windows(2).any(|part| part == b"{{") {
        return Ok(SourceLayout::Plain);
    }
    let reader = Reader::new(spell, source)?;
    let roots = reader.blocks(0..source.len());
    if roots.is_empty() {
        let template = reader.text(0..source.len())?;
        return Ok(if has_values(&template) {
            SourceLayout::Template { binding: binding(&template), template }
        } else {
            SourceLayout::Plain
        });
    }
    if roots.len() == 1 {
        let open = roots[0];
        let (_, name, rest) = block_name(reader.tags[open].inner(source)).expect("a paired block");
        if (name == b"patch" || name == b"record") && rest.is_empty() {
            reader.only_root(open)?;
            let header = reader.header(open)?;
            check_patch_shape(spell, &header, reader.at(reader.tags[open].open))?;
            let mut blocks = Vec::new();
            let mut ordinal = 0;
            let parts = reader.document(reader.body(open), &mut blocks, &mut ordinal)?;
            return Ok(SourceLayout::Document(Document { blocks, parts, whole: name == b"patch" }));
        }
        if name == b"seal" {
            reader
                .only_root(open)
                .map_err(|_| seal_not_exclusive(spell, reader.at(reader.tags[open].open)))?;
            let (site, span) = reader.seal(open, 1)?;
            return Ok(SourceLayout::Sealed(site, span));
        }
    }
    if roots
        .iter()
        .filter(|&&open| {
            block_name(reader.tags[open].inner(source)).is_some_and(|(_, name, _)| name == b"seal")
        })
        .count()
        > 1
    {
        return Err(syntax(spell, "a second seal cannot share the same container"));
    }
    let mut blocks = Vec::new();
    let mut ordinal = 0;
    let mut cursor = 0;
    for open in roots {
        let tag = &reader.tags[open];
        reader.only_air(cursor..tag.open)?;
        reader.push_slot(open, &mut blocks, &mut ordinal)?;
        cursor = reader.after(reader.close(open));
    }
    reader.only_air(cursor..source.len())?;
    Ok(SourceLayout::Fragments(blocks))
}

fn has_values(template: &Template) -> bool {
    template.elements.iter().any(|element| !matches!(element, TemplateElement::RawString(_)))
}

impl<'a> Reader<'a> {
    fn new(spell: &'a str, source: &'a [u8]) -> Result<Self, Error> {
        let mut cursor = lexical::Cursor::new(source);
        let mut tags = Vec::new();
        let mut pairs = Vec::new();
        let mut stack: Vec<(usize, &[u8], Scope)> = Vec::new();
        loop {
            let scope = stack.last().map_or(Scope::Template, |frame| frame.2);
            let Some(tag) = cursor.next_tag(scope) else { break };
            lexical::check(spell, source, &tag)?;
            let index = tags.len();
            let inner = tag.inner(source);
            tags.push(tag);
            pairs.push(None);
            let Some((opening, name, rest)) = block_name(inner) else { continue };
            if opening {
                if stack.len() == 3 {
                    return Err(syntax(
                        spell,
                        "only a document, a located fragment and its seal may nest",
                    ));
                }
                let body = match name {
                    b"seal" if scope == Scope::Seal => {
                        return Err(syntax(spell, "a seal cannot nest another seal"));
                    }
                    b"seal" => Scope::Seal,
                    b"patch" | b"record" if stack.is_empty() && rest.is_empty() => Scope::Context,
                    _ => Scope::Template,
                };
                stack.push((index, name, body));
            } else {
                if !rest.is_empty() {
                    return Err(syntax(spell, "a closing declaration takes no arguments"));
                }
                let Some((open, expected, _)) = stack.pop() else {
                    return Err(syntax(spell, "a closing block has no opening declaration"));
                };
                if name != expected {
                    return Err(syntax(spell, "the opening and closing block names differ"));
                }
                pairs[open] = Some(index);
            }
        }
        if !stack.is_empty() {
            return Err(syntax(spell, "a block has no closing declaration"));
        }
        let mapping = Template::compile("x").expect("a fixed literal compiles").mapping.remove(0);
        Ok(Self { spell, source, tags, pairs, mapping })
    }

    fn at(&self, offset: usize) -> (usize, usize) {
        let prefix = &self.source[..offset];
        (
            prefix.iter().filter(|&&b| b == b'\n').count() + 1,
            prefix.iter().rposition(|&b| b == b'\n').map_or(offset + 1, |i| offset - i),
        )
    }

    fn close(&self, open: usize) -> usize {
        self.pairs[open].expect("block pairing precedes admission")
    }

    /// A metadata line may consume its own ending, never the indentation before it.
    fn after(&self, tag: usize) -> usize {
        let token = &self.tags[tag];
        let end = token.close + 2;
        let start =
            self.source[..token.open].iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
        if self.source[start..token.open].iter().all(|b| matches!(b, b' ' | b'\t')) {
            if self.source[end..].starts_with(b"\r\n") {
                return end + 2;
            }
            if self.source[end..].starts_with(b"\n") {
                return end + 1;
            }
        }
        end
    }

    fn body(&self, open: usize) -> Range<usize> {
        self.after(open)..self.tags[self.close(open)].open
    }

    fn raw_body(&self, open: usize) -> Range<usize> {
        self.tags[open].close + 2..self.tags[self.close(open)].open
    }

    fn declaration(&self, open: usize) -> Range<usize> {
        self.tags[open].open..self.tags[self.close(open)].close + 2
    }

    fn blocks(&self, range: Range<usize>) -> Vec<usize> {
        let mut found = Vec::new();
        let mut index = self.tags.partition_point(|tag| tag.open < range.start);
        while index < self.tags.len() && self.tags[index].open < range.end {
            if let Some(close) = self.pairs[index] {
                found.push(index);
                index = close + 1;
            } else {
                index += 1;
            }
        }
        found
    }

    fn header(&self, open: usize) -> Result<HelperTemplate, Error> {
        let tag = &self.tags[open];
        let (_, name, _) = block_name(tag.inner(self.source)).expect("a paired opening block");
        let mut text = self.source[tag.open..tag.close + 2].to_vec();
        text.extend_from_slice(b"{{/");
        text.extend_from_slice(name);
        text.extend_from_slice(b"}}");
        let template = Template::compile(std::str::from_utf8(&text).expect("source is UTF-8"))
            .map_err(|error| compile_error(self.spell, &error))?;
        match template.elements.into_iter().find(|e| matches!(e, TemplateElement::HelperBlock(_))) {
            Some(TemplateElement::HelperBlock(block)) => Ok(*block),
            _ => Err(syntax(self.spell, "a fragment needs an ordinary block declaration")),
        }
    }

    fn only_root(&self, open: usize) -> Result<(), Error> {
        self.only_air(0..self.tags[open].open)?;
        self.only_air(self.tags[self.close(open)].close + 2..self.source.len())
    }

    fn only_air(&self, range: Range<usize>) -> Result<(), Error> {
        let template = self.text(range)?;
        if template.elements.iter().all(|e| match e {
            TemplateElement::RawString(text) => text.trim().is_empty(),
            TemplateElement::Comment(_) => true,
            _ => false,
        }) {
            Ok(())
        } else {
            Err(syntax(
                self.spell,
                "content outside any `patch` block or `record` block needs a complete document",
            ))
        }
    }

    fn text(&self, range: Range<usize>) -> Result<Template, Error> {
        let mut template = Template::new();
        let position = self.mapping.clone();
        let mut cursor = range.start;
        let start = self.tags.partition_point(|tag| tag.open < range.start);
        for tag in self.tags[start..].iter().take_while(|tag| tag.open < range.end) {
            let literal = Scope::Template.decode_literal(
                self.spell,
                &self.source[cursor..tag.open],
                Following::Tag,
            )?;
            if !literal.is_empty() {
                template.elements.push(TemplateElement::RawString(
                    String::from_utf8(literal).expect("source is UTF-8"),
                ));
                template.mapping.push(position.clone());
            }
            let raw = &self.source[tag.open..tag.close + 2];
            let element = if raw.starts_with(b"{{!") {
                TemplateElement::Comment(
                    String::from_utf8_lossy(tag.inner(self.source)).into_owned(),
                )
            } else {
                if raw.starts_with(b"{{{{") {
                    let name = String::from_utf8_lossy(&raw[4..raw.len().saturating_sub(2)]);
                    return Err(syntax(self.spell, &format!("block `{name}` is not supported")));
                }
                if raw.starts_with(b"{{{") || raw.starts_with(b"{{&") {
                    return Err(syntax(
                        self.spell,
                        "an unescaped expression (`{{{ ... }}}` or `{{& ...}}`) is not supported",
                    ));
                }
                if block_name(tag.inner(self.source)).is_some() {
                    return Err(syntax(
                        self.spell,
                        "a located body accepts text, expressions or one exclusive seal",
                    ));
                }
                let one = Template::compile(std::str::from_utf8(raw).expect("source is UTF-8"))
                    .map_err(|error| compile_error(self.spell, &error))?;
                one.elements
                    .into_iter()
                    .next()
                    .ok_or_else(|| syntax(self.spell, "an empty expression"))?
            };
            template.elements.push(element);
            let mut at = position.clone();
            (at.0, at.1) = self.at(tag.open);
            template.mapping.push(at);
            cursor = if raw.starts_with(b"{{!") { self.after_tag(tag) } else { tag.close + 2 };
        }
        let following = if self.tags.binary_search_by_key(&range.end, |tag| tag.open).is_ok() {
            Following::Tag
        } else {
            Following::End
        };
        let literal = Scope::Template.decode_literal(
            self.spell,
            &self.source[cursor..range.end],
            following,
        )?;
        if !literal.is_empty() {
            template.elements.push(TemplateElement::RawString(
                String::from_utf8(literal).expect("source is UTF-8"),
            ));
            template.mapping.push(position);
        }
        check_nodes(self.spell, &template.elements, &template)?;
        Ok(template)
    }

    fn after_tag(&self, tag: &Tag) -> usize {
        let index = self.tags.partition_point(|other| other.open < tag.open);
        self.after(index)
    }

    fn document(
        &self,
        range: Range<usize>,
        blocks: &mut Vec<SourceBlock>,
        ordinal: &mut usize,
    ) -> Result<Vec<Part>, Error> {
        let mut parts = Vec::new();
        let mut cursor = range.start;
        let mut index = self.tags.partition_point(|tag| tag.open < cursor);
        while cursor < range.end {
            // Only comments and child declarations can interrupt literal context.
            let end = self.tags[index].open;
            if cursor < end {
                let text = Scope::Context.decode_literal(
                    self.spell,
                    &self.source[cursor..end],
                    Following::Tag,
                )?;
                parts.push(Part::Text(text));
            }
            if end == range.end {
                break;
            }
            if let Some(close) = self.pairs[index] {
                parts.push(Part::Slot(self.push_slot(index, blocks, ordinal)?));
                index = close;
            }
            cursor = self.after(index);
            index += 1;
        }
        Ok(parts)
    }

    fn push_slot(
        &self,
        open: usize,
        blocks: &mut Vec<SourceBlock>,
        ordinal: &mut usize,
    ) -> Result<usize, Error> {
        let index = blocks.len();
        let slot = self.slot(open, index + 1, ordinal)?;
        if blocks.iter().any(|old| slot.block.name.is_some() && old.block.name == slot.block.name) {
            return Err(syntax(
                self.spell,
                "duplicate name; fragment names must be unique in the source",
            ));
        }
        blocks.push(slot);
        Ok(index)
    }

    fn slot(&self, open: usize, index: usize, ordinal: &mut usize) -> Result<SourceBlock, Error> {
        let header = self.header(open)?;
        let role = match name_of(&header.name).as_str() {
            "patch" => Role::Patch,
            "record" => Role::Record,
            other => {
                return Err(syntax(
                    self.spell,
                    &format!("block `{other}` is not supported; use patch, record or seal"),
                ));
            }
        };
        check_patch_shape(self.spell, &header, self.at(self.tags[open].open))?;
        let (selector, name) = selector(self.spell, &header, role)?;
        let range = self.body(open);
        let children = self.blocks(range.clone());
        let (body, seal, span, capture, template) = if let [child] = children.as_slice() {
            if name_of(&self.header(*child)?.name) != "seal" {
                return Err(syntax(self.spell, "a located fragment cannot nest another fragment"));
            }
            if !self.source[range.start..self.tags[*child].open].iter().all(u8::is_ascii_whitespace)
                || !self.source[self.tags[self.close(*child)].close + 2..range.end]
                    .iter()
                    .all(u8::is_ascii_whitespace)
            {
                return Err(seal_not_exclusive(self.spell, self.at(self.tags[open].open)));
            }
            *ordinal += 1;
            let (site, span) = self.seal(*child, *ordinal)?;
            (site.body, Some(site.seal), span, Capture::Local, None)
        } else if children.is_empty() {
            let template = self.text(range)?;
            let literal = !has_values(&template);
            let bound = binding(&template);
            let body = if literal {
                template
                    .elements
                    .iter()
                    .filter_map(|e| match e {
                        TemplateElement::RawString(s) => Some(s.as_bytes()),
                        _ => None,
                    })
                    .flatten()
                    .copied()
                    .collect()
            } else {
                Vec::new()
            };
            let capture = if literal {
                Capture::Local
            } else {
                bound.map_or(Capture::Generated, Capture::Shared)
            };
            (body, None, self.raw_body(open), capture, (!literal).then_some(template))
        } else {
            return Err(syntax(self.spell, "a located fragment cannot nest another fragment"));
        };
        Ok(SourceBlock {
            block: Block { index, role, name, selector, body, seal },
            span,
            capture,
            opening: self.tags[open].open..self.tags[open].close + 2,
            content: self.body(open),
            template,
        })
    }

    fn seal(&self, open: usize, ordinal: usize) -> Result<(SealSite, Range<usize>), Error> {
        let raw = &self.source[self.declaration(open)];
        let template = Template::compile(std::str::from_utf8(raw).expect("source is UTF-8"))
            .map_err(|error| compile_error(self.spell, &error))?;
        let block = template
            .elements
            .iter()
            .find_map(|element| match element {
                TemplateElement::HelperBlock(block) => Some(block.as_ref()),
                _ => None,
            })
            .ok_or_else(|| syntax(self.spell, "one seal block is required"))?;
        Ok((
            check_seal(self.spell, block, self.at(self.tags[open].open), ordinal)?,
            self.raw_body(open),
        ))
    }
}

/// The private editor replaces ciphertext with escaped bytes. Pair the same declarations
/// without admitting those bytes as base64 or including them in an editor diagnostic.
pub(crate) fn seal_spans(source: &[u8]) -> Option<Vec<Range<usize>>> {
    let reader = Reader::new("", source).ok()?;
    let mut spans = Vec::new();
    for (open, tag) in reader.tags.iter().enumerate() {
        if let Some((true, b"seal", rest)) = block_name(tag.inner(source)) {
            if !rest.is_empty() {
                return None;
            }
            spans.push(reader.raw_body(open));
        }
    }
    Some(spans)
}

fn selector(
    spell: &str,
    block: &HelperTemplate,
    role: Role,
) -> Result<(Selector, Option<String>), Error> {
    let invalid = |reason: &str| syntax(spell, reason);
    if !block.params.is_empty() {
        return Err(invalid("positional modes are unsupported; use prefix or boundaries"));
    }
    let mut values = std::collections::BTreeMap::new();
    for (key, param) in &block.hash {
        if !matches!(
            key.as_str(),
            "after" | "before" | "after_line" | "before_line" | "prefix" | "insert_before" | "name"
        ) {
            return Err(invalid(&format!("unknown fragment parameter {key}")));
        }
        let value = literal_text(param)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| invalid(&format!("{key} needs a non-empty string literal")))?;
        values.insert(key.as_str(), value);
    }
    let name = values.remove("name");
    if name
        .as_ref()
        .is_some_and(|v| !v.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')))
    {
        return Err(invalid("name uses ASCII letters, digits, underscores, or hyphens"));
    }
    let mut edge = |text, line| match (values.remove(text), values.remove(line)) {
        (None, None) => Ok(None),
        (Some(v), None) => Ok(Some(Boundary::Text(v))),
        (None, Some(v)) => LinePrefix::new(v).map(|v| Some(Boundary::Line(v))).map_err(invalid),
        _ => Err(invalid("choose only one boundary unit on each side")),
    };
    let bounds =
        Bounds { after: edge("after", "after_line")?, before: edge("before", "before_line")? };
    if bounds.after.is_some() && bounds.after == bounds.before {
        return Err(invalid("after and before must be distinct"));
    }
    let selected = if let Some(prefix) = values.remove("prefix") {
        let prefix = LinePrefix::new(prefix).map_err(invalid)?;
        let insert_before =
            values.remove("insert_before").map(LinePrefix::new).transpose().map_err(invalid)?;
        if insert_before.is_some() && role == Role::Record {
            return Err(invalid("record has no insertion intent; insert_before belongs to patch"));
        }
        if insert_before.as_ref().is_some_and(|v| {
            v.as_str().starts_with(prefix.as_str()) || prefix.as_str().starts_with(v.as_str())
        }) {
            return Err(invalid("insert_before needs a distinct line prefix"));
        }
        Selector::Line { prefix, bounds, insert_before }
    } else {
        if !values.is_empty() || (bounds.after.is_none() && bounds.before.is_none()) {
            return Err(invalid("a located fragment needs prefix or at least one boundary"));
        }
        Selector::Range(bounds)
    };
    Ok((selected, name))
}

fn syntax(spell: &str, reason: &str) -> Error {
    forbidden(
        spell,
        (1, 1),
        "an admitted text document",
        reason,
        "use located patch/record blocks, or one argument-free root document",
    )
}

pub(super) fn record_source(
    spell: &str,
    source: &[u8],
    blocks: &[SourceBlock],
    target: &[u8],
    whole: bool,
) -> Result<Vec<u8>, Error> {
    let locations =
        crate::patch::collect_locations(spell, blocks.iter().map(|slot| &slot.block), target, &[])?;
    let mut located: Vec<_> = blocks.iter().zip(locations).collect();
    located.sort_by_key(|(_, at)| (at.extent.start, at.extent.end));
    let root = if whole { "patch" } else { "record" };
    let mut out = format!("{{{{#{root}}}}}\n").into_bytes();
    let mut cursor = 0;
    for (slot, at) in located {
        if at.extent.start < cursor {
            return Err(collection_error(spell, "disjoint fragment reconstruction extents"));
        }
        append_context(spell, &target[cursor..at.extent.start], &mut out)?;
        let body = &source[slot.content.clone()];
        let at_start = line_air(&out);
        out.extend_from_slice(&source[slot.opening.clone()]);
        if at_start
            && (matches!(slot.block.selector, Selector::Range(_))
                || body.starts_with(b"\n")
                || body.starts_with(b"\r\n"))
        {
            out.push(b'\n');
        }
        out.extend_from_slice(body);
        let close_standalone = line_air(&out);
        out.extend_from_slice(format!("{{{{/{}}}}}", slot.block.role.name()).as_bytes());
        if close_standalone {
            out.push(b'\n');
        }
        cursor = at.extent.end;
    }
    append_context(spell, &target[cursor..], &mut out)?;
    out.extend_from_slice(format!("{{{{/{root}}}}}\n").as_bytes());
    Ok(out)
}

impl SourceBlock {
    pub(crate) fn encode_body(
        &self,
        spell: &str,
        source: &[u8],
        value: &[u8],
    ) -> Result<Vec<u8>, Error> {
        let mut encoded = Scope::Template.encode_literal(spell, value, Following::Tag)?;
        if line_air(&source[..self.opening.start])
            && (encoded.starts_with(b"\n") || encoded.starts_with(b"\r\n"))
        {
            encoded.insert(0, b'\n');
        }
        Ok(encoded)
    }
}

fn line_air(source: &[u8]) -> bool {
    let start = source.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
    source[start..].iter().all(|b| matches!(b, b' ' | b'\t'))
}

fn append_context(spell: &str, text: &[u8], out: &mut Vec<u8>) -> Result<(), Error> {
    std::str::from_utf8(text).map_err(|_| {
        collection_error(spell, "UTF-8 literal context; encrypt non-text regions before recording")
    })?;
    out.extend(Scope::Context.encode_literal(spell, text, Following::Tag)?);
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Following {
    End,
    Tag,
}

impl Scope {
    pub(super) fn decode_literal(
        self,
        spell: &str,
        text: &[u8],
        following: Following,
    ) -> Result<Vec<u8>, Error> {
        if following == Following::End && !text.windows(2).any(|part| part == b"{{") {
            return Ok(text.to_vec());
        }
        self.literal(spell, text, following, Direction::Decode)
    }

    pub(super) fn encode_literal(
        self,
        spell: &str,
        text: &[u8],
        following: Following,
    ) -> Result<Vec<u8>, Error> {
        if std::str::from_utf8(text).is_err() && text.windows(2).any(|v| v == b"{{") {
            return Err(binary_template(spell));
        }
        self.literal(spell, text, following, Direction::Encode)
    }

    fn literal(
        self,
        spell: &str,
        text: &[u8],
        following: Following,
        direction: Direction,
    ) -> Result<Vec<u8>, Error> {
        let mut out = Vec::with_capacity(text.len());
        let mut i = 0;
        while i < text.len() {
            let start = i;
            while i < text.len() && !matches!(text[i], b'\\' | b'{') {
                i += 1;
            }
            out.extend_from_slice(&text[start..i]);
            let start = i;
            while text.get(i) == Some(&b'\\') {
                i += 1;
            }
            let count = i - start;
            let rest = &text[i..];
            let opening = rest.strip_prefix(b"{{");
            let active = opening.is_some_and(|inner| self.recognizes(inner));
            // A final single brace also meets the next tag's opening brace.
            let edge = following == Following::Tag && (rest.is_empty() || rest == b"{");
            let quoted = match direction {
                Direction::Encode => active,
                Direction::Decode => opening.is_some() && count % 2 == 1,
            };
            if active && !quoted {
                return Err(syntax(
                    spell,
                    "an unterminated or unsupported tag occurs in literal text",
                ));
            }
            let slashes = match direction {
                _ if opening.is_none() && !edge => count,
                Direction::Encode => 2 * count + usize::from(quoted),
                Direction::Decode => count / 2,
            };
            out.resize(out.len() + slashes, b'\\');
            let width = if quoted { 2 } else { rest.len().min(1) };
            out.extend_from_slice(&rest[..width]);
            i += width;
        }
        Ok(out)
    }
}

#[derive(Clone, Copy)]
enum Direction {
    Encode,
    Decode,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn renderer() -> Renderer {
        Renderer::new(
            crate::data::Data::load(None, &[]).unwrap(),
            crate::seal::Vault::from_environment(),
        )
    }

    #[test]
    fn only_located_values_evaluate_inside_a_document() {
        let source = br#"{{#record}}
sources = ['{{ env("HOME") }}/projects']
{{#each users}}{{ name ~ "!" }}{{/each}}
{{! metadata }}
{{#patch prefix="threads = "}}4{{/patch}}
{{/record}}"#;
        let admitted = layout("home/x", source).unwrap();
        assert!(admitted.dependencies().next().is_none());
        let SourceLayout::Document(doc) = admitted else { panic!("a document") };
        let expected = b"sources = ['{{ env(\"HOME\") }}/projects']\n{{#each users}}{{ name ~ \"!\" }}{{/each}}\nthreads = 4\n";
        assert_eq!(renderer().materialize("home/x", &doc).unwrap().bytes, expected);
    }

    #[test]
    fn context_round_trips_at_real_tag_boundaries() {
        for text in [
            "{{ home }}",
            "{{ env(\"HOME\") }}",
            "{{#patches}}",
            "{{#seal}}",
            "{{/record}}",
            "{{! comment }}",
            "{{#record prefix=\"x=\"}}",
            "{{ #patch }}",
            "{{{#seal}}",
            "{{ 'unfinished",
            "{",
            "{{",
            "{{{",
            "\\{",
            "\\{{",
            "\\{{{",
            "\\{{home}}",
            "\\\\{{! x }}",
            "{{/patch}}{{#patch}}",
            "{{#each users}}\r\n{{/each}}\r\n",
        ] {
            for whole in [false, true] {
                let target = text.as_bytes();
                let source = record_source("home/x", b"", &[], target, whole).unwrap();
                let SourceLayout::Document(doc) = layout("home/x", &source).unwrap() else {
                    panic!("a document")
                };
                assert!(doc.blocks.is_empty());
                assert_eq!(
                    renderer().materialize("home/x", &doc).unwrap().bytes,
                    target,
                    "{text:?}"
                );
                assert_eq!(
                    record_source("home/x", &source, &doc.blocks, target, whole).unwrap(),
                    source
                );
            }
        }
    }

    #[test]
    fn legacy_escapes_and_live_bindings_keep_their_roles() {
        let source = br#"{{#patch}}
\{{ home }} {{ home }} {{user}}
{{#patch prefix="name="}}{{user}}{{/patch}}
{{/patch}}"#;
        let admitted = layout("home/x", source).unwrap();
        assert_eq!(admitted.dependencies().collect::<Vec<_>>(), ["user"]);
        let SourceLayout::Document(doc) = admitted else { panic!("a document") };
        assert!(matches!(&doc.parts[0], Part::Text(t) if t == b"{{ home }} {{ home }} {{user}}\n"));
    }

    #[test]
    fn malformed_reserved_tags_are_not_literal_context() {
        for invalid in [
            "{{!",
            "{{#record}}{{!-- missing end {{/record}}",
            "{{#record}}{{#seal}}AAAA{{/seal}}{{/record}}",
            "{{#record}}{{#patch prefix=\"a\" prefix=\"b\"}}x{{/patch}}{{/record}}",
            "{{#record}}{{#patch prefix=\"a\"}}{{~name}}{{/patch}}{{/record}}",
            "{{#record}}{{#patch prefix=\"a\"}}x{{/record}}{{/record}}",
            "{{#record}}{{#patch",
        ] {
            assert!(layout("home/x", invalid.as_bytes()).is_err(), "{invalid}");
        }
    }

    #[test]
    fn closing_declarations_cannot_hide_arguments_from_admission() {
        for source in [
            "{{#record}}text{{/record extra}}",
            "{{#patch prefix=\"x=\"}}v{{/patch name=\"other\"}}",
            "{{#seal}}AAAA{{/seal extra}}",
        ] {
            assert!(layout("home/x", source.as_bytes()).is_err());
        }
    }

    #[test]
    fn every_literal_spelling_round_trips_before_a_tag_and_at_eof() {
        let mut words = vec![Vec::new()];
        for length in 0..=7 {
            for word in &words {
                for scope in [Scope::Template, Scope::Context] {
                    for following in [Following::End, Following::Tag] {
                        let encoded = scope.encode_literal("home/x", word, following).unwrap();
                        assert_eq!(
                            scope.decode_literal("home/x", &encoded, following).unwrap(),
                            *word
                        );
                    }
                }
            }
            if length < 7 {
                words = words
                    .into_iter()
                    .flat_map(|word| {
                        (*b"\\{}xy").into_iter().map(move |byte| {
                            let mut next = word.clone();
                            next.push(byte);
                            next
                        })
                    })
                    .collect();
            }
        }
    }

    #[test]
    fn complete_recording_round_trips_line_frames_without_prefix_duplication() {
        for indent in ["", " ", "\t", " \t "] {
            for ending in ["", "\n", "\r\n"] {
                for value in
                    ["", "v", "中", "🙂", "{", "\\{", "{{x}}", "\\{{x}}", "\"quoted\"", "x\\"]
                {
                    let mut declaration = b"{{#record prefix=\"x=\" name=\"observed\"}}".to_vec();
                    declaration.extend(
                        Scope::Template
                            .encode_literal("home/x", value.as_bytes(), Following::Tag)
                            .unwrap(),
                    );
                    declaration.extend_from_slice(b"{{/record}}");
                    let admitted = layout("home/x", &declaration).unwrap();
                    let text = format!("literal=\\{{{{x}}}}\n{indent}x={value}{ending}");
                    let encoded = record_source(
                        "home/x",
                        &declaration,
                        admitted.blocks().unwrap(),
                        text.as_bytes(),
                        false,
                    )
                    .unwrap();
                    let SourceLayout::Document(doc) = layout("home/x", &encoded).unwrap() else {
                        panic!("a complete record")
                    };
                    assert_eq!(
                        renderer().materialize("home/x", &doc).unwrap().bytes,
                        text.as_bytes()
                    );
                }
            }
        }
    }

    #[test]
    fn complete_range_recording_preserves_literal_backslashes_at_tag_boundaries() {
        let source = br#"{{#patch after="START\\" before="END"}}value{{/patch}}"#;
        let admitted = layout("home/x", source).unwrap();
        let target = b"START\\valueEND\\";
        let encoded =
            record_source("home/x", source, admitted.blocks().unwrap(), target, false).unwrap();
        let SourceLayout::Document(doc) = layout("home/x", &encoded).unwrap() else {
            panic!("a complete record")
        };
        assert_eq!(renderer().materialize("home/x", &doc).unwrap().bytes, target);
    }

    #[test]
    fn convergent_output_does_not_replace_self_location() {
        let source = b"{{#record}}\n[A]\nx=v\n[B]\n{{#patch prefix=\"x=\" after_line=\"[A]\" before_line=\"[B]\"}}v{{/patch}}\n{{/record}}";
        let SourceLayout::Document(doc) = layout("home/x", source).unwrap() else {
            panic!("a document")
        };
        assert!(renderer().materialize("home/x", &doc).is_err());
    }

    #[test]
    fn range_capture_preserves_leading_empty_lines_and_literal_tags() {
        for body in ["", "\n", "\r\n", "\nvalue\n", " \t\n", "{{x}}\n", "\\{{x}}\n"] {
            let source = b"{{#record after_line=\"START\" before_line=\"END\"}}old\n{{/record}}";
            let admitted = layout("home/x", source).unwrap();
            let block = &admitted.blocks().unwrap()[0];
            let encoded = block.encode_body("home/x", source, body.as_bytes()).unwrap();
            let mut next = source[..block.span.start].to_vec();
            next.extend(encoded);
            next.extend_from_slice(&source[block.span.end..]);
            let updated = layout("home/x", &next).unwrap();
            assert_eq!(updated.blocks().unwrap()[0].block.body, body.as_bytes());
            let target = format!("START\n{body}END\n");
            let complete =
                record_source("home/x", &next, updated.blocks().unwrap(), target.as_bytes(), false)
                    .unwrap();
            let SourceLayout::Document(doc) = layout("home/x", &complete).unwrap() else {
                panic!("a complete document")
            };
            assert_eq!(renderer().materialize("home/x", &doc).unwrap().bytes, target.as_bytes());
        }
    }

    #[test]
    fn capture_only_bodies_are_not_evaluated_but_their_privacy_is_retained() {
        let source = b"{{#record prefix=\"secret=\"}}{{#seal}}AAAA{{/seal}}{{/record}}\n{{#patch prefix=\"x=\"}}2{{/patch}}";
        let rendered = renderer().render("home/x", source).unwrap();
        assert!(rendered.sealed());
        let Rendered::Fragments(blocks) = rendered else { panic!("located fragments") };
        assert_eq!(blocks[0].role, Role::Record);
        assert_eq!(blocks[1].body, b"2");
        assert!(
            layout("home/x", br#"{{#record prefix="x=" insert_before="y="}}v{{/record}}"#).is_err()
        );
    }
}
