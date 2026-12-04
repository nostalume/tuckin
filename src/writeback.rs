//! Repository-side writes: `init`, `add` and `absorb`.
//!
//! One object runs through this module: a pending write is a repository spelling plus the bytes
//! to put there. Each command builds its whole pending set before the first byte lands — a bad
//! spelling or a missing target costs zero writes — and every write goes through the same atomic
//! entry point as the deploy direction, with the admission that fits it.
//!
//! Nothing here re-judges an entry. `add` and `absorb` consume the scan; `absorb` reads sources
//! and targets itself instead of consuming the plan, so explicit recovery does not open old
//! ciphertext. Plain `edit` lives in its own module and loads no configuration, so a broken
//! `tuckin.toml` can still be opened and fixed with the command meant to fix it.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::process::Command;

use pulith::hash::DigestValue;
use pulith::local::{FileAdmission, LocalObservation, LocalPath};

use crate::config::{CONFIG, Config};
use crate::content::{self, SourceBlock, SourceLayout};
use crate::diag::{Code, Diag, Error, RepositoryWrite};
use crate::files::{open_regular, read_opened};
use crate::patch;
use crate::scan::{Entry, Repo, read_source, repository_entry, repository_kind};
use crate::seal::{Recipients, Vault};
use crate::spell::{self, Platform, SlashText, Spell};
use crate::state::{self, State};

mod maintenance;
mod secrets;
mod shared;

pub use secrets::SealAction;
pub(crate) use secrets::{SealInput, change_seals};

const SKELETON: &str = "schema = 1\n";

/// One repository file to write: the spelling, the bytes, and the second column of the line this
/// write reports.
///
/// `note` is `Some(target)` for an adoption, which names both ends of the copy, and `None` for a
/// write back into a source, which the source spelling already identifies. The report is a
/// projection of the pending set, so a command cannot print a row it did not write.
pub(crate) struct Pending {
    spell: String,
    bytes: Vec<u8>,
    note: Option<String>,
    admission: FileAdmission,
}

impl Pending {
    /// First adoption: the target's present bytes become a plain repository source.
    fn sourced(spell: &str, target: &str, bytes: Vec<u8>) -> Pending {
        Pending {
            spell: spell.to_string(),
            bytes,
            note: Some(target.to_string()),
            admission: FileAdmission::Absent,
        }
    }

    /// Write-back: the target's bytes replace the source's, and the spelling is the whole story.
    pub(crate) fn recaptured(spell: &str, bytes: Vec<u8>, source: &[u8]) -> Pending {
        Pending {
            spell: spell.to_string(),
            bytes,
            note: None,
            admission: FileAdmission::ReplaceMatching(DigestValue::sha256(source)),
        }
    }

    /// The repository's own configuration, in its smallest legal form.
    fn skeleton() -> Pending {
        Pending {
            spell: CONFIG.to_string(),
            bytes: SKELETON.as_bytes().to_vec(),
            note: None,
            admission: FileAdmission::Absent,
        }
    }

    /// The report line for this write, in the one `<name><TAB><value>` shape the other commands
    /// use; a write with no `note` is the one case where the left column stands alone.
    fn line(&self) -> String {
        match &self.note {
            Some(note) => format!("{}\t{note}\n", self.spell),
            None => format!("{}\n", self.spell),
        }
    }

    pub(crate) fn publish(&self, root: &Path) -> Result<(), Error> {
        check_repository_destination(root, &self.spell)?;
        LocalPath::new(root.join(&self.spell))
            .and_then(|target| target.publish_file(&self.bytes, self.admission.clone()))
            .map(|_| ())
            .map_err(|error| Error::bare(format!("{}: {error}", self.spell)))
    }

    /// The next index counts successful publications. A failed item leaves that prefix in place.
    fn commit_all(
        root: &Path,
        pending: &[Pending],
        operation: RepositoryWrite,
    ) -> Result<(), Error> {
        for (written, item) in pending.iter().enumerate() {
            if let Err(cause) = item.publish(root) {
                return Err(Error::RepositoryWriteStopped {
                    cause: Box::new(cause),
                    operation,
                    written,
                    spell: item.spell.clone(),
                });
            }
        }
        Ok(())
    }
}

fn check_repository_destination(root: &Path, spell: &str) -> Result<(), Error> {
    let observed = repository_entry(root, spell)?;
    match observed {
        LocalObservation::File { .. } | LocalObservation::Missing => Ok(()),
        other => Err(repository_kind(spell, other.kind(), "file").into()),
    }
}

/// `init`: one line about the repository published in the empty destination.
///
/// The current directory must be empty. A deployment check belongs to `status`.
pub fn init(root: &Path, from: Option<&str>) -> Result<String, Error> {
    ensure_empty(root)?;
    Vault::from_environment().check_location(root)?;
    let first = match from {
        None => {
            Pending::skeleton().publish(root)?;
            format!("skeleton\t{}\n", root.slash())
        }
        Some(source) => {
            clone_here(root, source)?;
            format!("cloned\t{source}\n")
        }
    };
    Ok(first)
}

/// Publish the identity first, then bind the first recipient using the observed configuration.
pub(crate) fn init_key(root: &Path) -> Result<String, Error> {
    let original = Config::source(root)?;
    let repo = Repo::with_config(root, Config::parse(&original)?)?;
    let vault = repo.vault();
    repo.placements([], &vault.check_location(root)?)?;
    let public = vault.prepare_identity()?;
    let mut seen = BTreeSet::new();
    let keys: Vec<_> = public.lines().filter(|key| seen.insert(*key)).collect();
    let first_binding = repo.recipients.is_none();
    if first_binding && keys.len() != 1 {
        return Err(Diag::new(Code::E1, "tuckin.toml: recipients")
            .missing("one unambiguous recipient for first-time setup")
            .current(format!("the identity file contains {} distinct public keys", keys.len()))
            .why("each listed recipient can decrypt new seals")
            .fix("set recipients explicitly, or select a file with one identity")
            .into());
    }
    let declaration = format!("recipients = {keys:?}");
    if !first_binding {
        return Ok(format!("{declaration}\n"));
    }
    let (bom, content) = original
        .strip_prefix('\u{feff}')
        .map_or(("", original.as_str()), |rest| ("\u{feff}", rest));
    let newline = if content.contains("\r\n") { "\r\n" } else { "\n" };
    let configured = format!("{bom}{declaration}{newline}{content}");
    Pending::recaptured(CONFIG, configured.into_bytes(), original.as_bytes()).publish(root)?;
    Ok(format!("configured\t{CONFIG}\trecipients\n"))
}

/// `add`: first adoption. The target's present bytes become a repository source, as text or as
/// one whole-file seal.
///
/// The spelling is translated by the same table the scanner uses, so the file lands exactly
/// where the next `status` will look for it. `FileAdmission::Absent` makes this first-only: a second
/// `add` cannot silently overwrite a source, and the no-replace rename is the OS's decision.
///
/// Encryption is explicit. Each source is prepared with the declared public recipients before
/// the first source is published.
pub fn add(root: &Path, selectors: &[String], encrypt: bool) -> Result<String, Error> {
    let mut wanted = spell::canon(selectors)?;
    if wanted.is_empty() {
        return Err(Error::bare("add needs at least one spelling"));
    }
    wanted.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    let (repo, _, identity) = Repo::scan_for(root)?;
    let recipients = encrypt.then(|| Recipients::require(repo.recipients.as_ref())).transpose()?;
    repo.admit_additions(&wanted)?;
    let platform = Platform::current();

    let mut placements = Vec::with_capacity(wanted.len());
    for spelling in &wanted {
        let spell = Spell::parse(spelling)?;
        let target = repo.table.translate(&spell, platform)?;
        check_repository_destination(root, spelling)?;
        placements.push((spelling.as_str(), target));
    }
    let positions = repo.placements(
        placements.iter().map(|(spell, target)| (*spell, target.as_str())),
        &identity,
    )?;

    let mut pending = Vec::with_capacity(placements.len());
    for &(spelling, ref target) in &placements {
        let mut file = open_regular(&positions[spelling], spelling, "target file")?
            .ok_or_else(|| Error::bare(format!("{target}: no target file to adopt")))?;
        let bytes = read_opened(&mut file, target, "target file")?;
        let bytes = match recipients {
            Some(recipients) => {
                let body = recipients.seal(&bytes).map_err(|failure| failure.diag(spelling, 1))?;
                whole_seal(&body)
            }
            None => content::literal_source(spelling, bytes)?,
        };
        pending.push(Pending::sourced(spelling, target, bytes));
    }
    Pending::commit_all(root, &pending, RepositoryWrite::Add)?;
    Ok(pending.iter().map(Pending::line).collect())
}

/// `absorb`: put the target's bytes back into the source's hole.
///
/// Collection reads the target and writes the source. Filled seals keep their ciphertext when
/// they already hold the collected value. Recovery from target bytes is explicit.
///
/// An absent target is a skip, not an error: there is no change to collect. So is an unfilled
/// seal: filling it requires an explicit seal write. A patch collects
/// only its owned interval or line suffix, leaving the source's declaration intact.
pub fn absorb(root: &Path, selectors: &[String]) -> Result<String, Error> {
    absorb_with(root, selectors, false, false)
}

pub fn absorb_whole(root: &Path, path: &str) -> Result<String, Error> {
    absorb_with(root, &[path.to_owned()], false, true)
}

fn absorb_with(
    root: &Path,
    selectors: &[String],
    rekey: bool,
    whole: bool,
) -> Result<String, Error> {
    let (repo, vault, identity) = Repo::scan_for(root)?;
    let entries = if whole {
        if selectors.len() != 1 {
            return Err(Error::bare("--whole requires one exact repository file"));
        }
        repo.exact_entries(selectors)?
    } else {
        repo.select_entries(selectors)?
    };
    let positions = repo.placements([], &identity)?;
    let mut edit = State::edit(root)?;
    let renderer = repo.renderer(&vault)?;
    let mut collection = Collection {
        renderer: &renderer,
        recipients: repo.recipients.as_ref(),
        shared: shared::SharedUpdates::default(),
        missing: std::collections::BTreeSet::new(),
        rekey,
    };
    let mut pending = Vec::new();
    let mut unresealed = String::new();
    for entry in entries {
        if let Some(write) = collected(
            root,
            entry,
            &positions[entry.spell.as_str()],
            edit.observe(),
            &mut unresealed,
            &mut collection,
            whole,
        )? {
            pending.push(write);
        }
    }
    collection.shared.require(&collection.missing)?;
    let mut text = String::new();
    let mut written = 0;
    if let Some(write) = collection.shared.prepare(
        &repo.source,
        &renderer,
        repo.recipients.as_ref(),
        false,
        rekey,
    )? {
        write.publish(root)?;
        if rekey {
            text.push_str(&format!("rekeyed\t{}\n", write.spell));
        } else {
            text.push_str(&write.line());
        }
        let limit =
            if std::io::IsTerminal::is_terminal(&std::io::stdout()) { 6 } else { usize::MAX };
        for label in collection.shared.labels().take(limit) {
            text.push_str(&format!("shared\t{label}\n"));
        }
        written += 1;
    }
    for item in pending {
        let result = (|| {
            if let Some(write) = item.write.as_ref() {
                edit.forget(item.position)?;
                write.publish(root)?;
                if rekey {
                    text.push_str(&format!("rekeyed\t{}\n", write.spell));
                } else {
                    text.push_str(&write.line());
                }
                written += 1;
            }
            edit.confirm(item.position, &item.record)
        })();
        if let Err(cause) = result {
            let spell = item.write.map_or_else(|| item.position.slash(), |write| write.spell);
            return Err(Error::RepositoryWriteStopped {
                cause: Box::new(cause),
                operation: RepositoryWrite::Absorb,
                written,
                spell,
            });
        }
    }
    text.push_str(&unresealed);
    if !rekey {
        text.push_str(&format!("updated\t{written}\n"));
    } else if selectors.len() != 1 || written == 0 {
        text.push_str(&format!("files\t{written}\n"));
    }
    Ok(text)
}

struct Collection<'a> {
    renderer: &'a content::Renderer,
    recipients: Option<&'a Recipients>,
    shared: shared::SharedUpdates,
    missing: std::collections::BTreeSet<crate::data::Address>,
    rekey: bool,
}

struct Collected<'a> {
    position: &'a Path,
    write: Option<Pending>,
    record: state::Record,
}

fn agreed(
    record: &mut state::Record,
    file: &state::File<'_>,
    selector: Option<&patch::Selector>,
    bytes: &[u8],
) {
    let slot = state::slot(selector);
    if let Some(tag) = file.fingerprint(&slot, bytes) {
        record.insert(slot, tag);
    }
}

/// One entry's collection, or `None` when there is nothing to collect.
///
/// The order is the plan's: shape first, then the target. A source that does not parse is the
/// source's problem, and it is reported before anything is read from the target.
fn collected<'a>(
    root: &Path,
    entry: &Entry,
    position: &'a Path,
    state: &State,
    unresealed: &mut String,
    collection: &mut Collection<'_>,
    whole: bool,
) -> Result<Option<Collected<'a>>, Error> {
    let renderer = collection.renderer;
    let vault = &renderer.vault;
    let recipients = collection.recipients;
    let rekey = collection.rekey;
    let source = read_source(root, &entry.spell)?;
    let layout = content::source_layout(&entry.spell, &source)?;
    if let SourceLayout::Sealed(site, _) = &layout
        && !rekey
        && site.body.is_empty()
    {
        if whole {
            return Err(content::unfilled_seal(&entry.spell, site.seal, None).into());
        }
        return Ok(None);
    }
    if let SourceLayout::Template { binding: Some(binding), .. } = &layout
        && !rekey
        && unfilled_binding(renderer, binding)
    {
        if whole {
            renderer.value(&entry.spell, &binding.key)?;
        }
        return Ok(None);
    }
    let Some(mut file) = open_regular(position, &entry.spell, "target file")? else {
        if whole {
            return Err(content::collection_error(
                &entry.spell,
                "an existing target for complete recording",
            ));
        }
        if rekey {
            let local = matches!(&layout, SourceLayout::Sealed(..))
                || layout
                    .blocks()
                    .is_some_and(|blocks| blocks.iter().any(|b| b.block.seal.is_some()));
            if local {
                return Err(content::collection_error(&entry.spell, "an existing recovery target"));
            }
            for key in content::dependencies(&entry.spell, &source)? {
                if let Some((address, crate::data::Stored::Sealed(_))) = renderer.data.resolve(&key)
                {
                    collection.missing.insert(address.clone());
                }
            }
        }
        let filled = match &layout {
            SourceLayout::Sealed(site, _) => !site.body.is_empty(),
            SourceLayout::Fragments(blocks)
            | SourceLayout::Document(content::Document { blocks, .. }) => blocks
                .iter()
                .any(|patch| patch.block.seal.is_some() && !patch.block.body.is_empty()),
            _ => false,
        };
        if filled {
            unresealed.push_str(&format!("unresealed\t{}\n", entry.spell));
        }
        return Ok(None);
    };
    let target = read_opened(&mut file, &entry.target, "target file")?;
    let file = state.file(position);
    let mut record = if rekey { file.record().clone() } else { state::Record::default() };
    let bytes = match layout {
        SourceLayout::Plain if rekey => None,
        SourceLayout::Plain => {
            agreed(&mut record, &file, None, &target);
            Some(content::literal_source(&entry.spell, target)?)
        }
        SourceLayout::Sealed(site, span) => {
            agreed(&mut record, &file, None, &target);
            match changed_seal(
                &entry.spell,
                vault,
                recipients,
                site.seal,
                &site.body,
                &target,
                rekey,
            )? {
                Some(body) => {
                    let mut result = Vec::with_capacity(source.len());
                    result.extend_from_slice(&source[..span.start]);
                    result.extend_from_slice(body.as_bytes());
                    result.extend_from_slice(&source[span.end..]);
                    Some(result)
                }
                None => None,
            }
        }
        SourceLayout::Fragments(blocks) => {
            let (bytes, captured) =
                collect_fragments(&entry.spell, &source, &blocks, &target, &file, collection)?;
            record = captured;
            if whole {
                require_filled(&entry.spell, &blocks, renderer)?;
                let next = content::source_layout(&entry.spell, &bytes)?;
                Some(content::record_source(
                    &entry.spell,
                    &bytes,
                    next.blocks().expect("fragments retained"),
                    &target,
                    false,
                )?)
            } else {
                Some(bytes)
            }
        }
        SourceLayout::Document(document) => {
            require_filled(&entry.spell, &document.blocks, renderer)?;
            let (bytes, captured) = collect_fragments(
                &entry.spell,
                &source,
                &document.blocks,
                &target,
                &file,
                collection,
            )?;
            record = captured;
            if document.whole {
                agreed(&mut record, &file, None, &target);
            }
            let next = content::source_layout(&entry.spell, &bytes)?;
            Some(content::record_source(
                &entry.spell,
                &bytes,
                next.blocks().expect("fragments retained"),
                &target,
                document.whole,
            )?)
        }
        SourceLayout::Template { binding, template } => {
            let generated = binding.is_none();
            if let Some(binding) = binding {
                if !rekey || private_binding(renderer, &binding) {
                    collect_binding(&entry.spell, &binding, None, &target, &file, collection)?;
                    agreed(&mut record, &file, None, &target);
                }
            } else if rekey {
                if private_dependencies(renderer, &entry.spell, &source)? {
                    return Err(template_hole(&entry.spell));
                }
            } else if file.matches(&state::slot(None), &target) != Some(true)
                && renderer.render_template(&entry.spell, &template)?.bytes != target
            {
                return Err(template_hole(&entry.spell));
            }
            if !rekey && generated {
                agreed(&mut record, &file, None, &target);
            }
            None
        }
    };
    record.validate()?;
    let write = bytes
        .filter(|bytes| *bytes != source)
        .map(|bytes| Pending::recaptured(&entry.spell, bytes, &source));
    Ok(Some(Collected { position, write, record }))
}

fn require_filled(
    spell: &str,
    blocks: &[SourceBlock],
    renderer: &content::Renderer,
) -> Result<(), Error> {
    for slot in blocks {
        if slot.block.seal.is_some() && slot.block.body.is_empty() {
            return Err(
                content::unfilled_seal(spell, slot.block.seal.unwrap(), Some(&slot.block)).into()
            );
        }
        if let Some(binding) = slot.capture.binding().filter(|b| unfilled_binding(renderer, b)) {
            renderer.value(spell, &binding.key)?;
        }
    }
    Ok(())
}

fn collect_fragments(
    spell: &str,
    source: &[u8],
    blocks: &[SourceBlock],
    target: &[u8],
    file: &state::File<'_>,
    collection: &mut Collection<'_>,
) -> Result<(Vec<u8>, state::Record), Error> {
    let renderer = collection.renderer;
    let vault = &renderer.vault;
    let recipients = collection.recipients;
    let rekey = collection.rekey;
    let ranges =
        patch::collect_ranges(spell, blocks.iter().map(|patch| &patch.block), target, &[])?;
    let mut record = if rekey { file.record().clone() } else { state::Record::default() };
    let mut output = Vec::with_capacity(source.len());
    let mut cursor = 0;
    for (patch, range) in blocks.iter().zip(&ranges) {
        let SourceBlock { block, span, .. } = patch;
        let value = &target[range.clone()];
        if !rekey && patch.capture.binding().is_some_and(|b| unfilled_binding(renderer, b)) {
            output.extend_from_slice(&source[cursor..span.end]);
            cursor = span.end;
            continue;
        }
        let shared_private = patch.capture.binding().is_some_and(|b| private_binding(renderer, b));
        if (!rekey && block.seal.is_none())
            || (block.seal.is_some() && (rekey || !block.body.is_empty()))
            || shared_private
        {
            agreed(&mut record, file, Some(&block.selector), value);
        }
        output.extend_from_slice(&source[cursor..span.start]);
        if let Some(binding) = patch.capture.binding() {
            if !rekey || shared_private {
                collect_binding(spell, binding, Some(&block.selector), value, file, collection)?;
            }
            output.extend_from_slice(&source[span.clone()]);
        } else if !matches!(patch.capture, content::Capture::Local) && rekey {
            if private_dependencies(renderer, spell, &source[span.clone()])? {
                return Err(content::collection_error(spell, "an invertible body"));
            }
            output.extend_from_slice(&source[span.clone()]);
        } else if !matches!(patch.capture, content::Capture::Local) {
            if file.matches(&state::slot(Some(&block.selector)), value) != Some(true)
                && renderer
                    .render_template(
                        spell,
                        patch
                            .template
                            .as_ref()
                            .expect("a generated fragment has an admitted template"),
                    )?
                    .bytes
                    != value
            {
                return Err(content::collection_error(spell, "an invertible body"));
            }
            output.extend_from_slice(&source[span.clone()]);
        } else if let Some(seal) = block.seal {
            if (rekey || !block.body.is_empty())
                && let Some(body) =
                    changed_seal(spell, vault, recipients, seal, &block.body, value, rekey)?
            {
                output.extend_from_slice(body.as_bytes());
            } else {
                output.extend_from_slice(&source[span.clone()]);
            }
        } else if rekey || block.body == value {
            output.extend_from_slice(&source[span.clone()]);
        } else {
            let encoded =
                patch.encode_body(spell, source, value).map_err(|_| body_encoding(spell))?;
            output.extend_from_slice(&encoded);
        }
        cursor = span.end;
    }
    output.extend_from_slice(&source[cursor..]);
    if output == source {
        return Ok((output, record));
    }
    let next = content::source_layout(spell, &output).map_err(|_| body_encoding(spell))?;
    let readback = next.blocks().ok_or_else(|| body_encoding(spell))?;
    if readback.len() != blocks.len()
        || readback.iter().zip(blocks).zip(ranges).any(|((new, old), range)| {
            (matches!(old.capture, content::Capture::Local)
                && !matches!(new.capture, content::Capture::Local))
                || new.block.role != old.block.role
                || new.block.name != old.block.name
                || new.block.selector != old.block.selector
                || new.block.seal != old.block.seal
                || (matches!(old.capture, content::Capture::Local)
                    && new.block.seal.is_none()
                    && new.block.body != target[range])
        })
    {
        return Err(body_encoding(spell));
    }
    Ok((output, record))
}

fn collect_binding(
    spell: &str,
    binding: &content::Binding,
    selector: Option<&patch::Selector>,
    current: &[u8],
    file: &state::File<'_>,
    collection: &mut Collection<'_>,
) -> Result<(), Error> {
    let renderer = collection.renderer;
    let address = renderer.data.address(&binding.key)?;
    if selector.is_some() && current.is_empty() {
        return Err(content::collection_error(spell, "a nonempty dynamic patch body"));
    }
    if collection.rekey {
        return collection.shared.insert(address, binding.capture(current)?);
    }
    let slot = state::slot(selector);
    if file.matches(&slot, current) == Some(true) {
        return Ok(());
    }
    let expected = binding.render(&renderer.value(spell, &binding.key)?.bytes)?;
    if expected == current {
        return Ok(());
    }
    if !matches!(
        renderer.data.get(&address),
        Some(crate::data::Stored::Plain(toml::Value::String(_)) | crate::data::Stored::Sealed(_))
    ) {
        return Err(content::collection_error(spell, "a shared text value"));
    }
    if file.matches(&slot, &expected) != Some(true) {
        return Err(shared::conflict(
            &address,
            "the target and definition diverged, or no trusted baseline exists",
        ));
    }
    collection.shared.insert(address, binding.capture(current)?)
}

fn private_binding(renderer: &content::Renderer, binding: &content::Binding) -> bool {
    matches!(renderer.data.resolve(&binding.key), Some((_, crate::data::Stored::Sealed(_))))
}

fn unfilled_binding(renderer: &content::Renderer, binding: &content::Binding) -> bool {
    matches!(renderer.data.resolve(&binding.key), Some((_, crate::data::Stored::Sealed(body))) if body.is_empty())
}

fn private_dependencies(
    renderer: &content::Renderer,
    spell: &str,
    source: &[u8],
) -> Result<bool, Error> {
    Ok(content::dependencies(spell, source)?
        .iter()
        .any(|key| matches!(renderer.data.resolve(key), Some((_, crate::data::Stored::Sealed(_))))))
}

fn changed_seal(
    spell: &str,
    vault: &Vault,
    recipients: Option<&Recipients>,
    seal: usize,
    ciphertext: &[u8],
    value: &[u8],
    rekey: bool,
) -> Result<Option<String>, Error> {
    let current = (!rekey)
        .then(|| vault.unseal(ciphertext).map_err(|failure| failure.diag(spell, seal)))
        .transpose()?;
    crate::seal::changed_body(spell, seal, current.as_deref(), value, recipients)
}

fn body_encoding(spell: &str) -> Error {
    Diag::new(Code::R1, spell)
        .missing("a body that reads back as the same bytes")
        .current("the target bytes cannot be written into these source tags")
        .why("the next deployment must read exactly what was collected")
        .fix("adjust the tag layout or use a seal for this body")
        .into()
}

/// Generated text cannot be assigned to one definition without an admitted inverse.
fn template_hole(spell: &str) -> Error {
    Diag::new(Code::Ab1, spell)
        .missing("a reversible single-value binding")
        .current("the source computes text without one writable definition")
        .why("writing generated text back would destroy its references")
        .fix("edit the referenced data in tuckin.toml, or use a single data reference for collection")
        .into()
}

/// The one spelling a whole-file seal may have. the source layout proved the file holds nothing else, so
/// rebuilding the container from these tags cannot move any other byte.
fn whole_seal(body: &str) -> Vec<u8> {
    format!("{{{{#seal}}}}{body}{{{{/seal}}}}").into_bytes()
}

fn ensure_empty(root: &Path) -> Result<(), Error> {
    let mut entries =
        fs::read_dir(root).map_err(|e| io_error("read current directory", root, &e))?;
    if let Some(entry) = entries.next() {
        let name = entry
            .map_err(|e| io_error("read directory entry", root, &e))?
            .file_name()
            .to_string_lossy()
            .into_owned();
        return Err(Error::bare(format!(
            "{}: the current directory is not empty (contains {name}); init needs it empty",
            root.display()
        )));
    }
    Ok(())
}

/// The clone is built beside the destination, validated, and only then swapped in. A failed
/// clone, invalid layout or failed installation attempts cleanup and directory restoration.
/// Failed recovery retains the original error and names the paths that need attention.
fn clone_here(root: &Path, source: &str) -> Result<(), Error> {
    let parent = root
        .parent()
        .ok_or_else(|| Error::bare(format!("{}: no parent directory", root.display())))?;
    let temp = spare_dir(parent)?;
    let outcome = clone_into(source, &temp)
        .and_then(|()| {
            if matches!(repository_entry(&temp, CONFIG)?, LocalObservation::Missing) {
                Err(Error::bare(format!("{source}: the cloned repository has no {CONFIG}")))
            } else {
                Repo::validate_layout(&temp)?;
                Ok(())
            }
        })
        .and_then(|()| swap(root, parent, &temp));
    if outcome.is_err() {
        let cleanup = match fs::remove_dir_all(&temp) {
            Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
            result => result.map_err(|error| io_error("remove temporary clone", &temp, &error)),
        };
        return Error::after_cleanup(outcome, cleanup);
    }
    outcome
}

fn clone_into(source: &str, dest: &Path) -> Result<(), Error> {
    // `--` ends the option list: a source beginning with `-` is a name, not a git option.
    // stdio is inherited, so git asks for credentials itself; the tool never reads or stores
    // them. `--quiet` keeps a successful clone from writing anything to the tool's stdout.
    let status = Command::new("git")
        .arg("clone")
        .arg("--quiet")
        .arg("--")
        .arg(source)
        .arg(dest)
        .status()
        .map_err(|e| {
            if e.kind() == ErrorKind::NotFound {
                Error::bare("git: required for cloning; unpack a repository snapshot and run tuckin status there")
            } else {
                Error::bare(format!("git: cannot start: {e}"))
            }
        })?;
    if !status.success() {
        return Err(Error::bare(format!("git clone: {status}")));
    }
    Ok(())
}

/// A freshly created sibling directory. `git clone` accepts an existing empty destination, so
/// creating it first makes the name ours and makes a leftover from an earlier run harmless.
fn spare_dir(parent: &Path) -> Result<PathBuf, Error> {
    let pid = std::process::id();
    for serial in 0..64 {
        let path = parent.join(format!(".tuckin-init-{pid}-{serial}"));
        match fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(io_error("create clone directory", &path, &e)),
        }
    }
    Err(Error::bare(format!("{}: no free clone directory", parent.display())))
}

/// Remove the empty destination, then rename the validated clone into place.
fn swap(root: &Path, parent: &Path, temp: &Path) -> Result<(), Error> {
    // Windows cannot remove or rename this process's current directory.
    env::set_current_dir(parent).map_err(|e| io_error("change directory", parent, &e))?;
    let mut removed = false;
    let result = (|| {
        fs::remove_dir(root).map_err(|e| io_error("remove empty directory", root, &e))?;
        removed = true;
        fs::rename(temp, root).map_err(|e| io_error("rename clone into place", root, &e))
    })();
    let result = if result.is_err() && removed {
        Error::after_cleanup(
            result,
            fs::create_dir(root).map_err(|error| io_error("restore empty directory", root, &error)),
        )
    } else {
        result
    };
    Error::after_cleanup(
        result,
        env::set_current_dir(root)
            .map_err(|error| io_error("restore current directory", root, &error)),
    )
}

fn io_error(action: &str, path: &Path, error: &std::io::Error) -> Error {
    // Diagnostics keep the native spelling: a path in an error message is something the reader
    // may paste back into this shell. Only result text has one canonical spelling.
    Error::bare(format!("{}: cannot {action}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;
    use std::time::Duration;
    use tempfile::TempDir;

    #[test]
    fn a_failed_clone_installation_restores_the_directory_in_its_own_process() {
        for occupied in [false, true] {
            let base = TempDir::new().unwrap();
            let root = base.path().join("repository");
            fs::create_dir(&root).unwrap();
            if occupied {
                fs::write(root.join("keep"), b"keep").unwrap();
            }
            let out = crate::process::output(
                Command::new(std::env::current_exe().unwrap())
                    .args(["--exact", "writeback::tests::clone_recovery_child", "--nocapture"])
                    .env("TUCKIN_CLONE_TEST", &root)
                    .stdin(Stdio::null()),
                Duration::from_secs(60),
                64 * 1024,
            )
            .unwrap();
            assert!(out.status.success(), "{out:?}");
            assert!(String::from_utf8_lossy(&out.stdout).contains("restored\t"), "{out:?}");
            assert!(root.is_dir());
            assert_eq!(fs::read_dir(&root).unwrap().count(), usize::from(occupied));
        }
    }

    #[test]
    fn clone_recovery_child() {
        let Some(root) = std::env::var_os("TUCKIN_CLONE_TEST") else { return };
        let root = PathBuf::from(root);
        env::set_current_dir(&root).unwrap();
        let result = swap(&root, root.parent().unwrap(), &root.with_file_name("missing-clone"));
        assert!(matches!(result, Err(Error::Bare(_))), "{result:?}");
        assert_eq!(
            env::current_dir().unwrap().canonicalize().unwrap(),
            root.canonicalize().unwrap()
        );
        println!("restored\t{}", root.display());
    }
}
