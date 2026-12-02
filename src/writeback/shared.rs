//! Collect shared values once and prepare one conditional configuration write.

use std::collections::BTreeMap;

use crate::config::CONFIG;
use crate::content::Renderer;
use crate::data::{Address, Stored};
use crate::diag::{Code, Diag, Error};
use crate::seal::Recipients;

use super::Pending;

#[derive(Default)]
pub(super) struct SharedUpdates(BTreeMap<Address, Vec<u8>>);

impl SharedUpdates {
    pub(super) fn insert(&mut self, address: Address, value: Vec<u8>) -> Result<(), Error> {
        if let Some(previous) = self.0.get(&address) {
            if previous != &value {
                return Err(conflict(&address, "selected consumers supplied different values"));
            }
        } else {
            self.0.insert(address, value);
        }
        Ok(())
    }

    pub(super) fn prepare(
        &self,
        source: &str,
        renderer: &Renderer,
        recipients: Option<&Recipients>,
        encrypt: bool,
        rekey: bool,
    ) -> Result<Option<Pending>, Error> {
        let mut changes = Vec::new();
        for (address, value) in &self.0 {
            let text = std::str::from_utf8(value)
                .map_err(|_| conflict(address, "a shared value must be UTF-8 text"))?;
            let old = renderer.data.get(address);
            let private = encrypt || matches!(old, Some(Stored::Sealed(_)));
            if !rekey
                && let Some(stored) = old
                && (!encrypt || matches!(stored, Stored::Sealed(_)))
                && !matches!(stored, Stored::Sealed(body) if body.is_empty())
                && renderer.value_at(&address.label(), address)?.bytes == *value
            {
                continue;
            }
            let replacement = if private {
                let sealed = Recipients::require(recipients)?
                    .seal(value)
                    .map_err(|failure| failure.diag(&address.label(), 1))?;
                let mut table = toml_edit::InlineTable::new();
                table.insert("seal", sealed.into());
                toml_edit::Value::InlineTable(table)
            } else {
                text.into()
            };
            changes.push((address, replacement));
        }
        if changes.is_empty() {
            return Ok(None);
        }
        let parsed = toml_edit::Document::parse(source)
            .map_err(|_| Error::bare("tuckin.toml: could not locate data definitions"))?;
        let edits: Option<Vec<_>> = changes
            .iter()
            .map(|(address, value)| {
                let old = data_item(parsed.as_item(), address)?;
                let seal = value.as_inline_table().and_then(|table| table.get("seal"));
                let (item, value) = match (old.get("seal"), seal) {
                    (Some(old), Some(seal)) => (old, seal),
                    _ => (old, value),
                };
                Some((item.span()?, value.to_string()))
            })
            .collect();
        let output = if let Some(mut edits) = edits {
            edits.sort_by_key(|(span, _)| span.start);
            let capacity = edits
                .iter()
                .fold(source.len(), |size, (span, value)| size - span.len() + value.len());
            let mut output = String::with_capacity(capacity);
            let mut cursor = 0;
            for (span, value) in edits {
                output.push_str(&source[cursor..span.start]);
                output.push_str(&value);
                cursor = span.end;
            }
            output.push_str(&source[cursor..]);
            output
        } else {
            let mut document = parsed.into_mut();
            for (address, value) in changes {
                let table = if let Some(layer) = &address.layer {
                    &mut document["data"][format!("@{layer}")]
                } else {
                    &mut document["data"]
                };
                if let Some(seal) = value.as_inline_table().and_then(|t| t.get("seal"))
                    && let Some(old) =
                        table.get_mut(&address.key).and_then(|item| item.get_mut("seal"))
                {
                    replace_value(old, seal.clone());
                } else {
                    replace_value(&mut table[&address.key], value);
                }
            }
            let mut output = document.to_string();
            if source.starts_with('\u{feff}') && !output.starts_with('\u{feff}') {
                output.insert(0, '\u{feff}');
            }
            if !source.ends_with('\n') {
                output = output.trim_end_matches('\n').to_owned();
            }
            if source.contains("\r\n") && !source.replace("\r\n", "").contains('\n') {
                output = output.replace("\r\n", "\n").replace('\n', "\r\n");
            }
            output
        };
        Ok(Some(Pending::recaptured(CONFIG, output.into_bytes(), source.as_bytes())))
    }

    pub(super) fn require(
        &self,
        addresses: &std::collections::BTreeSet<Address>,
    ) -> Result<(), Error> {
        for address in addresses {
            if !self.0.contains_key(address) {
                return Err(conflict(
                    address,
                    "no selected target supplied a reversible recovery value",
                ));
            }
        }
        Ok(())
    }

    pub(super) fn labels(&self) -> impl Iterator<Item = String> + '_ {
        self.0.keys().map(Address::label)
    }
}

fn data_item<'a>(root: &'a toml_edit::Item, address: &Address) -> Option<&'a toml_edit::Item> {
    let table = root.get("data")?;
    let table = match &address.layer {
        Some(layer) => table.get(format!("@{layer}"))?,
        None => table,
    };
    table.get(&address.key)
}

fn replace_value(item: &mut toml_edit::Item, mut value: toml_edit::Value) {
    if let Some(old) = item.as_value() {
        *value.decor_mut() = old.decor().clone();
    }
    *item = toml_edit::Item::Value(value);
}

pub(super) fn conflict(address: &Address, reason: &str) -> Error {
    Diag::new(Code::Ab1, address.label())
        .missing("one representable, explicitly selected value")
        .current(reason)
        .why("a shared definition has one writer")
        .fix("select a trusted consumer with absorb PATH --seal=NAME, or edit this definition")
        .into()
}
