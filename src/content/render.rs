use super::*;
use crate::data::{Address, Data, Stored};
use crate::seal::{Failure, Vault};
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet};

/// Formatting keeps the bytes and their protection requirement together.
#[derive(Clone, PartialEq, Eq)]
pub(crate) struct Product {
    pub(crate) bytes: Vec<u8>,
    pub(crate) private: bool,
}

impl std::fmt::Debug for Product {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.private { f.write_str("Private") } else { self.bytes.fmt(f) }
    }
}

/// One admitted data plane and one lazy identity cache serve the run.
pub struct Renderer {
    pub(crate) data: Data,
    pub(crate) vault: Vault,
    opened: BTreeMap<Address, OnceCell<Result<Vec<u8>, Failure>>>,
}

impl Renderer {
    pub(crate) fn new(data: Data, vault: Vault) -> Self {
        let opened = data
            .definitions()
            .filter_map(|(address, stored)| {
                matches!(stored, Stored::Sealed(_)).then(|| (address.clone(), OnceCell::new()))
            })
            .collect();
        Self { data, vault, opened }
    }

    pub fn render(&self, spell: &str, source: &[u8]) -> Result<Rendered, Error> {
        self.render_with(spell, source, false)
    }

    pub(crate) fn render_public(&self, spell: &str, source: &[u8]) -> Result<Rendered, Error> {
        self.render_with(spell, source, true)
    }

    fn render_with(&self, spell: &str, source: &[u8], public: bool) -> Result<Rendered, Error> {
        let Some(template) = parse_source(spell, source)? else {
            return Ok(Rendered::Whole(source.to_vec()));
        };
        let form = source_form(spell, source, &template)?;
        if public
            && (!matches!(form, SourceForm::Text)
                || references(&template)
                    .iter()
                    .any(|key| matches!(self.data.resolve(key), Some((_, Stored::Sealed(_))))))
        {
            return Err(evaluation_error(spell, "scripts require a whole public template"));
        }
        match form {
            SourceForm::Text => {
                let value = self.render_template(spell, &template)?;
                let rendered = Rendered::Whole(value.bytes);
                Ok(if value.private { Rendered::Private(Box::new(rendered)) } else { rendered })
            }
            SourceForm::Sealed(site) => Ok(Rendered::Sealed(site)),
            SourceForm::Patch(specs) => {
                let mut private = false;
                let mut blocks = Vec::with_capacity(specs.len());
                for (offset, spec) in specs.into_iter().enumerate() {
                    let index = offset + 1;
                    let (body, seal) = match spec.body {
                        BodySpec::Seal(site) => (site.body, Some(site.seal)),
                        BodySpec::Text(template) => {
                            let value = self.render_template(spell, template)?;
                            if value.bytes.is_empty() && !template.elements.is_empty() {
                                return Err(empty_rendered_body(spell, index));
                            }
                            private |= value.private;
                            (value.bytes, None)
                        }
                    };
                    blocks.push(Block {
                        index,
                        name: spec.name,
                        selector: spec.selector,
                        body,
                        seal,
                    });
                }
                let rendered = Rendered::Patch(blocks);
                Ok(if private { Rendered::Private(Box::new(rendered)) } else { rendered })
            }
        }
    }

    pub(crate) fn value(&self, spell: &str, key: &str) -> Result<Product, Error> {
        let (address, _) = self
            .data
            .resolve(key)
            .ok_or_else(|| evaluation_error(spell, format!("data key {key:?} is not defined")))?;
        self.value_at(spell, address)
    }

    pub(crate) fn value_at(&self, spell: &str, address: &Address) -> Result<Product, Error> {
        let stored = self
            .data
            .get(address)
            .ok_or_else(|| evaluation_error(spell, "the definition is not in this snapshot"))?;
        let bytes = match stored {
            Stored::Plain(value) => match value {
                toml::Value::String(text) => text.as_bytes().to_vec(),
                toml::Value::Integer(value) => value.to_string().into_bytes(),
                toml::Value::Float(value) => value.to_string().into_bytes(),
                toml::Value::Boolean(value) => value.to_string().into_bytes(),
                _ => unreachable!("the data plane admits scalars"),
            },
            Stored::Sealed(body) => {
                if body.is_empty() {
                    return Err(Diag::new(Code::E1, address.label())
                        .missing("a filled shared seal")
                        .current("the shared definition is unfilled")
                        .why("the selected source needs its value")
                        .fix(format!("run tuckin edit tuckin.toml --seal={}", address.key))
                        .into());
                }
                let opened = self.opened[address].get_or_init(|| self.vault.unseal(body));
                let bytes = opened.as_ref().map_err(|error| error.diag(&address.label(), 1))?;
                std::str::from_utf8(bytes).map_err(|_| {
                    evaluation_error(spell, format!("{} is not UTF-8 text", address.label()))
                })?;
                bytes.clone()
            }
        };
        Ok(Product { bytes, private: matches!(stored, Stored::Sealed(_)) })
    }

    fn parameter(&self, spell: &str, parameter: &Parameter) -> Result<Product, Error> {
        match parameter {
            Parameter::Path(_) => self.value(spell, &name_of(parameter)),
            Parameter::Literal(value) => Ok(Product {
                bytes: value.as_str().map_or_else(|| value.to_string(), str::to_owned).into_bytes(),
                private: false,
            }),
            _ => unreachable!("the vocabulary admitted scalar arguments"),
        }
    }

    fn expression(&self, spell: &str, expression: &HelperTemplate) -> Result<Product, Error> {
        Ok(if matches!(expression.name, Parameter::Path(_)) {
            self.value(spell, &name_of(&expression.name))?
        } else {
            let name = name_of(&expression.name);
            if matches!(name.as_str(), "env" | "which")
                && expression.params.iter().any(|p| {
                    matches!(p, Parameter::Path(_))
                        && matches!(self.data.resolve(&name_of(p)), Some((_, Stored::Sealed(_))))
                })
            {
                return Err(evaluation_error(
                    spell,
                    format!("{name} requires a public query argument"),
                ));
            }
            let args: Vec<_> = expression
                .params
                .iter()
                .map(|p| self.parameter(spell, p))
                .collect::<Result<_, _>>()?;
            let private = args.iter().any(|value| value.private);
            let text = |index: usize| {
                std::str::from_utf8(&args[index].bytes).expect("template values are UTF-8")
            };
            let output = match name.as_str() {
                "quote" => quote(text(0)),
                "join" => args
                    .iter()
                    .map(|a| std::str::from_utf8(&a.bytes).unwrap())
                    .collect::<Vec<_>>()
                    .join(MAIN_SEPARATOR_STR),
                "env" => std::env::var(text(0)).map_err(|_| {
                    evaluation_error(
                        spell,
                        format!(
                            "environment variable '{}' is not defined or not valid UTF-8",
                            text(0)
                        ),
                    )
                })?,
                "which" => which::which(text(0))
                    .map_err(|_| {
                        evaluation_error(spell, format!("no executable '{}' on PATH", text(0)))
                    })?
                    .to_str()
                    .ok_or_else(|| evaluation_error(spell, "executable path is not UTF-8"))?
                    .to_owned(),
                _ => unreachable!("the function vocabulary is closed"),
            };
            Product { bytes: output.into_bytes(), private }
        })
    }

    fn render_template(&self, spell: &str, template: &Template) -> Result<Product, Error> {
        let mut result = Product { bytes: Vec::new(), private: false };
        for (index, element) in template.elements.iter().enumerate() {
            let (line, column) = position(template, index);
            let value = match element {
                TemplateElement::RawString(text) => {
                    result.bytes.extend_from_slice(text.as_bytes());
                    continue;
                }
                TemplateElement::Comment(_) => continue,
                TemplateElement::Expression(expression) => self
                    .expression(spell, expression)
                    .map_err(|error| error.at_source(spell, line, column))?,
                _ => unreachable!("content was admitted before evaluation"),
            };
            result.private |= value.private;
            result.bytes.extend(value.bytes);
        }
        Ok(result)
    }
}

fn evaluation_error(spell: &str, reason: impl Into<String>) -> Error {
    Diag::new(Code::R1, spell)
        .missing("available template input")
        .current(reason)
        .why("the selected expression needs this value")
        .fix("correct the reference or its definition in tuckin.toml")
        .into()
}

pub(crate) fn quote(text: &str) -> String {
    serde_json::to_string(text).expect("a string serializes").replace('\u{7f}', "\\u007f")
}

/// One shared value and its explicit text format.
#[derive(Debug, Clone)]
pub(crate) struct Binding {
    pub(crate) key: String,
    prefix: Vec<u8>,
    suffix: Vec<u8>,
    quoted: bool,
}

impl Binding {
    pub(crate) fn render(&self, value: &[u8]) -> Result<Vec<u8>, Error> {
        let text =
            std::str::from_utf8(value).map_err(|_| collection_error(&self.key, "UTF-8 text"))?;
        let mut output = self.prefix.clone();
        output.extend(if self.quoted { quote(text).into_bytes() } else { value.to_vec() });
        output.extend_from_slice(&self.suffix);
        Ok(output)
    }

    pub(crate) fn capture(&self, bytes: &[u8]) -> Result<Vec<u8>, Error> {
        let body = bytes
            .strip_prefix(self.prefix.as_slice())
            .and_then(|b| b.strip_suffix(self.suffix.as_slice()))
            .ok_or_else(|| collection_error(&self.key, "the binding's fixed prefix and suffix"))?;
        let text =
            std::str::from_utf8(body).map_err(|_| collection_error(&self.key, "UTF-8 text"))?;
        if self.quoted {
            let decoded: String = serde_json::from_str(text)
                .map_err(|_| collection_error(&self.key, "canonical quoted text"))?;
            if quote(&decoded) != text {
                return Err(collection_error(&self.key, "canonical quoted text"));
            }
            Ok(decoded.into_bytes())
        } else {
            Ok(body.to_vec())
        }
    }
}

pub(super) fn binding(template: &Template) -> Option<Binding> {
    let mut prefix = Vec::new();
    let mut suffix = Vec::new();
    let mut selected = None;
    for element in &template.elements {
        match element {
            TemplateElement::RawString(text) => {
                if selected.is_some() {
                    suffix.extend_from_slice(text.as_bytes());
                } else {
                    prefix.extend_from_slice(text.as_bytes());
                }
            }
            TemplateElement::Comment(_) => {}
            TemplateElement::Expression(expression) if selected.is_none() => {
                let (key, quoted) = match &expression.name {
                    Parameter::Path(path) if is_bare_key(path) => {
                        (name_of(&expression.name), false)
                    }
                    Parameter::Name(name) if name == "quote" && expression.params.len() == 1 => {
                        let parameter = &expression.params[0];
                        if !matches!(parameter, Parameter::Path(path) if is_bare_key(path)) {
                            return None;
                        }
                        (name_of(parameter), true)
                    }
                    _ => return None,
                };
                selected = Some((key, quoted));
            }
            _ => return None,
        }
    }
    selected.map(|(key, quoted)| Binding { key, prefix, suffix, quoted })
}

pub(crate) fn dependencies(spell: &str, source: &[u8]) -> Result<Vec<String>, Error> {
    if let Some(template) = parse_source(spell, source)? {
        source_form(spell, source, &template)?;
        Ok(references(&template).into_iter().collect())
    } else {
        Ok(Vec::new())
    }
}

fn references(template: &Template) -> BTreeSet<String> {
    fn walk(template: &Template, keys: &mut BTreeSet<String>) {
        for element in &template.elements {
            if let TemplateElement::Expression(expression)
            | TemplateElement::HelperBlock(expression) = element
            {
                if matches!(expression.name, Parameter::Path(_)) {
                    keys.insert(name_of(&expression.name));
                }
                for parameter in &expression.params {
                    if matches!(parameter, Parameter::Path(_)) {
                        keys.insert(name_of(parameter));
                    }
                }
                if let Some(body) = &expression.template {
                    walk(body, keys);
                }
            }
        }
    }
    let mut keys = BTreeSet::new();
    walk(template, &mut keys);
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoted_bindings_round_trip_all_unicode_scalars() {
        let text: String = (0..=0x10ffff).filter_map(char::from_u32).collect();
        let template = Template::compile("password = {{quote value}},").unwrap();
        let binding = binding(&template).unwrap();
        let rendered = binding.render(text.as_bytes()).unwrap();
        assert_eq!(binding.capture(&rendered).unwrap(), text.as_bytes());
        let configured =
            crate::config::Config::parse(&format!("[data]\nx = {}", quote(&text))).unwrap();
        assert_eq!(configured.data.unwrap()["x"].as_str().unwrap(), text);
        for target in
            [b"password = \"\\u0061\",".as_slice(), b"password = \"a\" ,", b"changed = \"a\","]
        {
            assert!(binding.capture(target).is_err());
        }
    }
}
