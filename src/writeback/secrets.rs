//! Explicit seal writes resolve one value before reading supplied or deployed input.

use std::borrow::Cow;
use std::io::{self, IsTerminal, Read};
use std::ops::Range;
use std::path::Path;

use crate::config::{CONFIG, Config};
use crate::content::{self, SourceLayout};
use crate::diag::Error;
use crate::files::{open_regular, read_opened};
use crate::patch;
use crate::scan::{Repo, is_metadata, read_source};
use crate::seal::{self, IdentityLocation, Recipients, Vault};
use crate::spell;

use super::maintenance::{self, Selection};
use super::{Pending, whole_seal};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SealAction {
    /// An unnamed selection is valid only when the file has one body.
    Seal {
        name: Option<String>,
        rekey: bool,
    },
    Rekey,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum SealInput {
    Source,
    Target,
}

struct Body<'a> {
    span: &'a Range<usize>,
    patch: Option<&'a content::SourceBlock>,
    old: Option<(usize, &'a [u8])>,
}

pub(crate) fn change_seals(
    root: &Path,
    selectors: &[String],
    action: SealAction,
    input: SealInput,
) -> Result<String, Error> {
    let (name, replace) = match action {
        SealAction::Rekey => return maintenance::rekey(root, selectors, input),
        SealAction::Seal { name, rekey } => (name, rekey),
    };
    let names = spell::canon(selectors)?;
    let [path] = names.as_slice() else {
        return Err(Error::bare("--seal requires one exact repository file"));
    };
    if path == CONFIG {
        return maintenance::seal_shared(
            root,
            path,
            Selection::Data(name.as_deref()),
            replace,
            input,
        );
    }
    if is_metadata(path.split('/').next().unwrap_or_default()) {
        return Err(Error::bare(format!("{path}: choose a sealed source file or patch")));
    }
    let source = read_source(root, path)?;
    let layout = content::source_layout(path, &source)?;
    let patch = match &layout {
        SourceLayout::Fragments(blocks)
        | SourceLayout::Document(content::Document { blocks, .. }) => {
            Some(selected_fragment(path, blocks, name.as_deref())?)
        }
        _ => None,
    };
    let selected = match &layout {
        SourceLayout::Template { binding: Some(binding), .. } if name.is_none() => {
            Some((binding, None))
        }
        SourceLayout::Fragments(_) | SourceLayout::Document(_) => {
            let patch = patch.expect("the selected patch");
            patch.capture.binding().map(|binding| (binding, Some(patch.block.index)))
        }
        _ => None,
    };
    if let Some((binding, index)) = selected {
        return maintenance::seal_shared(
            root,
            path,
            Selection::Binding { binding, layout: &layout, index },
            replace,
            input,
        );
    }
    let body = match &layout {
        SourceLayout::Sealed(site, span) if name.is_none() => {
            Body { span, patch: None, old: Some((site.seal, &site.body)) }
        }
        SourceLayout::Sealed(..) => {
            return Err(Error::bare(format!(
                "{path}: use --seal without a name for a whole-file seal"
            )));
        }
        SourceLayout::Fragments(_) | SourceLayout::Document(_) => {
            let patch = patch.expect("the selected patch");
            if !matches!(patch.capture, content::Capture::Local) {
                return Err(content::collection_error(
                    path,
                    "a local value or single shared binding",
                ));
            }
            Body {
                span: &patch.span,
                patch: Some(patch),
                old: patch.block.seal.map(|ordinal| (ordinal, patch.block.body.as_slice())),
            }
        }
        _ => return Err(content::collection_error(path, "a whole-file seal or located fragment")),
    };
    let config = Config::load(root)?;
    let vault = Vault::configured(config.identity_file.as_ref());
    let identity = vault.check_location(root)?;
    let recipients = config.recipients.clone();
    let recipients = Recipients::require(recipients.as_ref())?;
    let ordinal = body.old.map_or(1, |(ordinal, _)| ordinal);
    let old = if !replace {
        body.old
            .filter(|(_, bytes)| !bytes.is_empty())
            .map(|(_, bytes)| vault.unseal(bytes).map_err(|failure| failure.diag(path, ordinal)))
            .transpose()?
    } else {
        None
    };
    let value = match input {
        SealInput::Source => {
            read_secret(path, body.patch.and_then(|patch| patch.block.name.as_deref()))?
        }
        SealInput::Target => {
            let repo = Repo::with_config(root, config)?;
            capture(&repo, path, &identity, &layout, body.patch.map(|patch| patch.block.index))?
        }
    };
    if let Some(patch) = body.patch {
        patch
            .block
            .selector
            .prepare_body(Cow::Borrowed(&value))
            .map_err(|reason| patch::body_error(path, &patch.block, reason))?;
    }
    let changed = if let Some(sealed) =
        seal::changed_body(path, ordinal, old.as_deref(), &value, Some(recipients))?
    {
        let replacement =
            if body.old.is_some() { sealed.into_bytes() } else { whole_seal(&sealed) };
        let mut result = source[..body.span.start].to_vec();
        result.extend(replacement);
        result.extend_from_slice(&source[body.span.end..]);
        Pending::recaptured(path, result, &source).publish(root)?;
        true
    } else {
        false
    };
    let mut report = format!("{}\t{path}", if changed { "sealed" } else { "unchanged" });
    if let Some(name) = body.patch.and_then(|patch| patch.block.name.as_deref()) {
        report.push('\t');
        report.push_str(name);
    }
    report.push('\n');
    Ok(report)
}

fn selected_fragment<'a>(
    path: &str,
    blocks: &'a [content::SourceBlock],
    name: Option<&str>,
) -> Result<&'a content::SourceBlock, Error> {
    blocks
        .iter()
        .find(|patch| {
            name.map_or(blocks.len() == 1, |name| patch.block.name.as_deref() == Some(name))
        })
        .ok_or_else(|| {
            let names: Vec<_> =
                blocks.iter().filter_map(|patch| patch.block.name.as_deref()).collect();
            let choice = if names.is_empty() {
                "add name= to the chosen fragment and use --seal=NAME".to_owned()
            } else {
                format!(
                    "use --seal=NAME with {}",
                    names.into_iter().take(6).collect::<Vec<_>>().join(", ")
                )
            };
            Error::bare(format!(
                "{path}: select one fragment; {choice}; use edit {path} for local seals"
            ))
        })
}

pub(super) fn capture(
    repo: &Repo,
    path: &str,
    identity: &IdentityLocation,
    layout: &SourceLayout,
    index: Option<usize>,
) -> Result<Vec<u8>, Error> {
    let entry = repo.entries.iter().find(|entry| entry.spell == path).ok_or_else(|| {
        Error::bare(format!("{path}: choose an exact source with a target on this machine"))
    })?;
    let positions = repo.placements([], identity)?;
    let mut target = open_regular(&positions[path], path, "target file")?
        .ok_or_else(|| Error::bare(format!("{}: target file is missing", entry.target)))?;
    let bytes = read_opened(&mut target, &entry.target, "target file")?;
    let range = match layout {
        SourceLayout::Fragments(patches)
        | SourceLayout::Document(content::Document { blocks: patches, .. }) => {
            let index = index.expect("a selected patch");
            let ranges = patch::collect_ranges(
                path,
                patches.iter().map(|patch| &patch.block),
                &bytes,
                &[index],
            )?;
            ranges[index - 1].clone()
        }
        _ => 0..bytes.len(),
    };
    Ok(bytes[range].to_vec())
}

pub(super) fn read_secret(path: &str, name: Option<&str>) -> Result<Vec<u8>, Error> {
    let stdin = io::stdin();
    let bytes = if stdin.is_terminal() {
        let label = name.unwrap_or("selected seal");
        rpassword::prompt_password(format!("{path} ({label}): "))
            .map(String::into_bytes)
            .map_err(|error| Error::bare(format!("{path}: could not read secret input: {error}")))?
    } else {
        let mut bytes = Vec::new();
        stdin
            .lock()
            .read_to_end(&mut bytes)
            .map_err(|error| Error::bare(format!("{path}: could not read stdin: {error}")))?;
        bytes
    };
    if bytes.is_empty() {
        return Err(Error::bare(format!(
            "{path}: empty secret input; enter a nonempty value at the hidden prompt or pipe its raw bytes to stdin; nothing was written"
        )));
    }
    Ok(bytes)
}
