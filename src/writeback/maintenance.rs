//! Ciphertext maintenance follows definitions, independently of deployment selection.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{IsTerminal, Read};
use std::path::Path;

use crate::config::{CONFIG, Config};
use crate::content::{self, Binding, Renderer, SourceLayout};
use crate::data::{Data, Stored};
use crate::diag::{Error, RepositoryWrite};
use crate::files::open_regular;
use crate::scan::{Repo, is_git_metadata, is_metadata};
use crate::seal::{Recipients, Vault};
use crate::spell::{self, SlashText};

use super::Pending;
use super::secrets::{SealInput, read_secret};
use super::shared::SharedUpdates;

pub(super) enum Selection<'a> {
    Data(Option<&'a str>),
    Binding { binding: &'a Binding, layout: &'a SourceLayout, index: Option<usize> },
}

pub(super) fn seal_shared(
    root: &Path,
    path: &str,
    selection: Selection<'_>,
    rekey: bool,
    input: SealInput,
) -> Result<String, Error> {
    let (name, binding, layout, index) = match selection {
        Selection::Data(name) => (name, None, None, None),
        Selection::Binding { binding, layout, index } => (None, Some(binding), Some(layout), index),
    };
    let original = Config::source(root)?;
    let config = Config::parse(&original)?;
    let data = Data::load(config.data.as_ref(), &crate::data::read_tags(root)?)?;
    let selector = binding
        .map(|b| b.key.as_str())
        .or(name)
        .or_else(|| {
            let mut names = data.definitions().filter(|(address, value)| {
                matches!(value, Stored::Sealed(_))
                    && data.resolve(&address.key).is_some_and(|(active, _)| active == *address)
            });
            let first = names.next()?;
            names.next().is_none().then_some(first.0.key.as_str())
        })
        .ok_or_else(|| Error::bare("select a shared value with --seal=NAME"))?
        .to_owned();
    let address = data.address(&selector)?;
    let vault = Vault::configured(config.identity_file.as_ref());
    let identity = vault.check_location(root)?;
    let renderer = Renderer::new(data, vault);
    let recipients = config.recipients.clone();
    Recipients::require(recipients.as_ref())?;
    let value = if input == SealInput::Source {
        read_secret(CONFIG, Some(&address.label()))?
    } else {
        let binding = binding
            .ok_or_else(|| Error::bare("absorb needs a consumer with a target, not tuckin.toml"))?;
        let repo = Repo::with_config(root, config)?;
        let bytes = super::secrets::capture(
            &repo,
            path,
            &identity,
            layout.expect("a consumer layout"),
            index,
        )?;
        binding.capture(&bytes)?
    };
    std::str::from_utf8(&value).map_err(|_| content::collection_error(&selector, "UTF-8 text"))?;
    if let Some(binding) = binding {
        let rendered = binding.render(&value)?;
        if let Some(index) = index {
            if let Some(SourceLayout::Patch(blocks)) = layout {
                if rendered.is_empty()
                    || (matches!(
                        blocks[index - 1].block.selector,
                        crate::patch::Selector::Line { .. }
                    ) && !crate::patch::single_line(&rendered))
                {
                    return Err(content::collection_error(path, "a representable patch body"));
                }
            }
        }
    }
    let mut updates = SharedUpdates::default();
    updates.insert(address.clone(), value)?;
    let write = updates.prepare(&original, &renderer, recipients.as_ref(), true, rekey)?;
    let status = if let Some(write) = write {
        write.publish(root)?;
        "sealed"
    } else {
        "unchanged"
    };
    Ok(format!("{status}\t{CONFIG}\t{}\n", address.label()))
}

pub(super) fn rekey(root: &Path, selectors: &[String], input: SealInput) -> Result<String, Error> {
    if input == SealInput::Target {
        return super::absorb_with(root, selectors, true);
    }
    let original = Config::source(root)?;
    let config = Config::parse(&original)?;
    let data = Data::load(config.data.as_ref(), &crate::data::read_tags(root)?)?;
    let renderer = Renderer::new(data, Vault::configured(config.identity_file.as_ref()));
    renderer.vault.check_location(root)?;
    let selectors = spell::canon(selectors)?;
    let all = selectors.is_empty();
    let roots: Vec<_> = if config.keys.is_empty() {
        vec!["home".to_owned(), "etc".to_owned()]
    } else {
        config.keys.iter().map(|row| row.key.split('/').next().unwrap().to_owned()).collect()
    };
    let files = inventory(root)?;
    for selector in &selectors {
        if selector != CONFIG && !files.iter().any(|file| spell::matches_selector(file, selector)) {
            return Err(Error::bare(format!("{selector}: no source matches this selector")));
        }
    }
    let mut addresses = BTreeSet::new();
    if all || selectors.iter().any(|s| s == CONFIG) {
        addresses.extend(
            renderer
                .data
                .definitions()
                .filter_map(|(a, value)| matches!(value, Stored::Sealed(_)).then_some(a.clone())),
        );
    }
    let mut pending = Vec::new();
    let mut definitions = 0;
    let mut unfilled = 0;
    for path in files {
        let selected = all || selectors.iter().any(|s| spell::matches_selector(&path, s));
        if !selected {
            continue;
        }
        let mapped = roots
            .iter()
            .any(|root| path.split('/').next().is_some_and(|name| name.eq_ignore_ascii_case(root)));
        let mut file = open_regular(&root.join(&path), &path, "repository file")?
            .ok_or_else(|| content::collection_error(&path, "an existing source"))?;
        let mut source = Vec::new();
        if all && !mapped {
            (&mut file)
                .take(2)
                .read_to_end(&mut source)
                .map_err(|e| Error::bare(format!("{path}: {e}")))?;
            if source != b"{{" {
                continue;
            }
        }
        file.read_to_end(&mut source).map_err(|e| Error::bare(format!("{path}: {e}")))?;
        if all && !mapped && !content::starts_seal(&source) {
            continue;
        }
        if !all {
            for key in content::dependencies(&path, &source)? {
                if let Some((address, Stored::Sealed(_))) = renderer.data.resolve(&key) {
                    addresses.insert(address.clone());
                }
            }
        }
        if !content::has_seal(&source) {
            continue;
        }
        let layout = content::source_layout(&path, &source)?;
        if all && !mapped && !matches!(layout, SourceLayout::Sealed(..)) {
            continue;
        }
        let mut edits = BTreeMap::new();
        match layout {
            SourceLayout::Sealed(site, span) => {
                if !site.body.is_empty() {
                    edits.insert(span.start, (span, site));
                } else {
                    unfilled += 1;
                }
            }
            SourceLayout::Patch(blocks) => {
                for block in blocks {
                    if let Some(seal) = block.block.seal {
                        if !block.block.body.is_empty() {
                            edits.insert(
                                block.span.start,
                                (
                                    block.span,
                                    content::SealSite {
                                        seal,
                                        container: content::Container::Patch,
                                        body: block.block.body,
                                    },
                                ),
                            );
                        } else {
                            unfilled += 1;
                        }
                    }
                }
            }
            _ => {}
        }
        if edits.is_empty() {
            continue;
        }
        let recipients = Recipients::require(config.recipients.as_ref())?;
        let mut result = Vec::with_capacity(source.len());
        let mut cursor = 0;
        for (_, (span, site)) in edits {
            let plaintext =
                renderer.vault.unseal(&site.body).map_err(|e| e.diag(&path, site.seal))?;
            let sealed = recipients.seal(&plaintext).map_err(|e| e.diag(&path, site.seal))?;
            result.extend_from_slice(&source[cursor..span.start]);
            result.extend_from_slice(sealed.as_bytes());
            cursor = span.end;
            definitions += 1;
        }
        result.extend_from_slice(&source[cursor..]);
        pending.push(Pending::recaptured(&path, result, &source));
    }
    let mut shared = SharedUpdates::default();
    for address in addresses {
        let stored = renderer.data.get(&address).expect("the selected definition");
        if matches!(stored, Stored::Sealed(body) if body.is_empty()) {
            unfilled += 1;
            continue;
        }
        let value = renderer.value_at(&address.label(), &address)?;
        shared.insert(address, value.bytes)?;
        definitions += 1;
    }
    if let Some(write) =
        shared.prepare(&original, &renderer, config.recipients.as_ref(), false, true)?
    {
        pending.push(write);
    }
    pending.sort_by(|a, b| a.spell.cmp(&b.spell));
    Pending::commit_all(root, &pending, RepositoryWrite::Rekey)?;
    let limit = if std::io::stdout().is_terminal() { 6 } else { usize::MAX };
    let mut report: String =
        pending.iter().take(limit).map(|write| format!("rekeyed\t{}\n", write.spell)).collect();
    if all || pending.len() != 1 {
        report.push_str(&format!("definitions\t{definitions}\n"));
    }
    if unfilled != 0 {
        report.push_str(&format!("unfilled\t{unfilled}\n"));
    }
    Ok(report)
}

/// Names are discovered once; deployment exclusions do not erase ciphertext ownership.
fn inventory(root: &Path) -> Result<Vec<String>, Error> {
    let mut directories = vec![root.to_path_buf()];
    let mut files = Vec::new();
    while let Some(directory) = directories.pop() {
        for entry in std::fs::read_dir(&directory).map_err(|e| Error::bare(e.to_string()))? {
            let entry = entry.map_err(|e| Error::bare(e.to_string()))?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if is_git_metadata(&name) || (directory == root && is_metadata(&name)) {
                continue;
            }
            let path = entry.path();
            let kind = entry.file_type().map_err(|e| Error::bare(e.to_string()))?;
            if kind.is_dir() {
                directories.push(path);
            } else if kind.is_file() {
                files.push(path.strip_prefix(root).expect("a child").slash());
            }
        }
    }
    files.sort();
    Ok(files)
}
