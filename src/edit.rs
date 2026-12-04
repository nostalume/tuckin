//! `edit`: expand every seal into a private temporary file, hand it to `$EDITOR`, collapse back.
//!
//! The temporary file is the only place a seal's plaintext exists outside the target, and it
//! lives for one editor round trip: it is published privately outside the repository and removed
//! with its session. The source holds ciphertext before and after; only bodies the editor changed
//! are re-sealed, because age draws a fresh file key each time and an untouched field would
//! otherwise churn on every save.
//!
//! The temporary file is the source itself with the bodies expanded, so public text around a
//! body is the editor's to change and comes back as written. What must survive unchanged is the
//! seal structure: the bodies are paired by their tags, and a file whose seals no longer line up
//! with the ones it was given is refused rather than guessed at.
//!
//! A validated source supplies both the seal and its byte span. A broken source can still be
//! opened as text for repair.

use std::borrow::Cow;
use std::env;
use std::ffi::OsString;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::process::Command;

use pulith::local::{FileAdmission, LocalObservation, LocalPath};

use crate::config::{CONFIG, Config};
use crate::content::{self, SealSite, SourceLayout};
use crate::diag::Error;
use crate::files::read_regular;
use crate::scan::{is_git_metadata, is_metadata, read_source, repository_entry, repository_kind};
use crate::seal::{self, Recipients, Vault};

#[cfg(windows)]
mod windows;

const EDITOR_VARIABLE: &str = "EDITOR";

/// Hand each named file to the editor, expanding and collapsing the seals it holds.
///
/// Files are done one at a time, in spelling order: an editor is interactive, so a failure in a
/// later file cannot undo an earlier save. Nothing is printed; the editor is the output.
pub fn edit(root: &Path, selectors: &[String]) -> Result<String, Error> {
    let mut context = None;
    let names = selected(root, selectors)?;
    let editor = editor()?;
    for name in &names {
        let path = root.join(name);
        if !is_metadata(name) {
            let source = read_source(root, name)?;
            if let Some(expansion) = expansion(name, &source)? {
                let (config, vault) = match &context {
                    Some(context) => context,
                    None => {
                        let config = Config::load(root)?;
                        let vault = Vault::configured(config.identity_file.as_ref());
                        vault.check_location(root)?;
                        context.insert((config, vault))
                    }
                };
                rewrite(
                    root,
                    &editor,
                    name,
                    &source,
                    expansion,
                    vault,
                    config.recipients.as_ref(),
                )?;
                continue;
            }
        }
        editable(root, name)?;
        run(&editor, &path, root, name)?;
    }
    Ok(String::new())
}

/// The editable domain: an existing regular file inside the repository that is not git's own
/// metadata. Deliberately no repository configuration load or translation — `tuckin.toml` is one of the
/// files this command exists to repair, and a broken one must still be openable.
fn selected(root: &Path, selectors: &[String]) -> Result<Vec<String>, Error> {
    let mut names = crate::spell::canon(selectors)?;
    if names.is_empty() {
        names.push(CONFIG.to_string());
    }
    names.sort_by(|a, b| a.as_bytes().cmp(b.as_bytes()));
    // Every name is checked before the first editor starts: a run naming two files with one bad
    // path should not leave the first file already edited.
    for name in &names {
        editable(root, name)?;
    }
    Ok(names)
}

struct Editor {
    program: OsString,
    args: Vec<OsString>,
}

impl Editor {
    fn parse(text: &str) -> Result<Self, Error> {
        if Path::new(text).is_file() {
            return Ok(Self { program: text.into(), args: Vec::new() });
        }
        #[cfg(windows)]
        let words = windows::editor_args(text).map_err(|error| {
            Error::bare(format!(
                "edit: cannot parse EDITOR: {error}; quote the executable path and its arguments"
            ))
        })?;
        #[cfg(unix)]
        let words: Vec<OsString> = shlex::split(text)
            .ok_or_else(|| Error::bare("edit: invalid EDITOR quoting; close quotes around the executable path and arguments"))?
            .into_iter().map(OsString::from).collect();
        let mut words = words.into_iter();
        let program = words
            .next()
            .filter(|word| !word.is_empty())
            .ok_or_else(|| Error::bare("edit: EDITOR needs a program, for example code --wait"))?;
        Ok(Self { program, args: words.collect() })
    }
}

/// Parse an executable and its arguments without evaluating a shell command.
fn editor() -> Result<Editor, Error> {
    let editor = env::var(EDITOR_VARIABLE)
        .map_err(|_| Error::bare("edit: $EDITOR is not set"))?
        .trim()
        .to_string();
    if editor.is_empty() {
        return Err(Error::bare("edit: $EDITOR is empty"));
    }
    Editor::parse(&editor)
}

/// What a sealed source needs in order to survive an editor round trip: where its bodies are,
/// what each body stands for now, and what its container declares.
struct Expansion {
    bodies: Vec<(SealSite, Range<usize>)>,
    whole: bool,
}

/// Opens broken sources as raw text so the editor can repair them.
fn expansion(name: &str, source: &[u8]) -> Result<Option<Expansion>, Error> {
    if name == CONFIG {
        return Ok(None);
    }
    let Ok(layout) = content::source_layout(name, source) else { return Ok(None) };
    let whole = matches!(&layout, SourceLayout::Sealed(..));
    let bodies = layout.into_seals();
    Ok((!bodies.is_empty()).then_some(Expansion { bodies, whole }))
}

impl Expansion {
    /// The bytes each body stands for now. An empty body is not an error here: it expands to the
    /// bytes its container already declares, and stays empty unless the editor changes them.
    fn plaintext(&self, vault: &Vault, name: &str) -> Result<Vec<Vec<u8>>, Error> {
        self.bodies
            .iter()
            .map(|(site, _)| match site.body.is_empty() {
                true => Ok(Vec::new()),
                false => vault
                    .unseal(&site.body)
                    .map_err(|failure| Error::from(failure.diag(name, site.seal))),
            })
            .collect()
    }

    /// The source with each body replaced by its plaintext in the wire format.
    fn wire(&self, source: &[u8], plain: &[Vec<u8>]) -> Vec<u8> {
        let mut wire = Vec::with_capacity(source.len());
        let mut cursor = 0;
        for ((_, span), plain) in self.bodies.iter().zip(plain) {
            wire.extend_from_slice(&source[cursor..span.start]);
            wire.extend_from_slice(&encode_wire(plain));
            cursor = span.end;
        }
        wire.extend_from_slice(&source[cursor..]);
        wire
    }

    /// The edited file with every changed body re-sealed. The text around the bodies is the
    /// editor's — the temporary file is the source, so a public line added there is a public line
    /// added to the source. An unchanged body keeps its original bytes, empty or not: re-sealing
    /// it would produce a different ciphertext for the same plaintext.
    fn collapse(
        &self,
        name: &str,
        source: &[u8],
        edited: &[u8],
        plain: &[Vec<u8>],
        recipients: Option<&Recipients>,
    ) -> Result<Vec<u8>, Error> {
        let Some(spans) = content::seal_spans(edited) else {
            return Err(edited_seals(name));
        };
        if spans.len() != self.bodies.len() {
            return Err(edited_seals(name));
        }
        let mut out = Vec::with_capacity(edited.len());
        let mut cursor = 0;
        let mut bodies = Vec::with_capacity(spans.len());
        for (index, span) in spans.iter().enumerate() {
            out.extend_from_slice(&edited[cursor..span.start]);
            cursor = span.end;
            let body = decode_wire(&edited[span.clone()]);
            if let Some(sealed) = seal::changed_body(
                name,
                self.bodies[index].0.seal,
                Some(&plain[index]),
                &body,
                recipients,
            )? {
                out.extend_from_slice(sealed.as_bytes());
            } else {
                out.extend_from_slice(&source[self.bodies[index].1.clone()]);
            }
            bodies.push(body);
        }
        out.extend_from_slice(tail(
            source,
            self.bodies.last().map(|(_, span)| span),
            &edited[cursor..],
        ));
        let layout = content::source_layout(name, &out).map_err(|_| edited_seals(name))?;
        if matches!(&layout, SourceLayout::Sealed(..)) != self.whole {
            return Err(edited_seals(name));
        }
        let count = match &layout {
            SourceLayout::Sealed(..) => 1,
            SourceLayout::Fragments(blocks)
            | SourceLayout::Document(content::Document { blocks, .. }) => {
                for patch in blocks {
                    if let Some(ordinal) = patch.block.seal {
                        let body = bodies.get(ordinal - 1).ok_or_else(|| edited_seals(name))?;
                        patch.block.selector.prepare_body(Cow::Borrowed(body)).map_err(
                            |reason| crate::patch::body_error(name, &patch.block, reason),
                        )?;
                    }
                }
                blocks.iter().filter(|patch| patch.block.seal.is_some()).count()
            }
            _ => 0,
        };
        if count != self.bodies.len() {
            return Err(edited_seals(name));
        }
        Ok(out)
    }
}

/// The bytes after the last seal body. A text editor adds a final newline to a file that has
/// none, and for a whole-file seal the source ends at the close tag; those added line breaks are
/// the editor's, not the file's, so they are dropped. Any other difference is the editor's text.
fn tail<'a>(source: &'a [u8], last: Option<&std::ops::Range<usize>>, edited: &'a [u8]) -> &'a [u8] {
    let source_tail = &source[last.map_or(source.len(), |span| span.end)..];
    let Some(added) = edited.strip_prefix(source_tail) else {
        return edited;
    };
    if added.iter().all(|byte| matches!(byte, b'\r' | b'\n')) { source_tail } else { edited }
}

/// The expand, edit, collapse round trip for one file. Nothing reaches the source until the
/// editor has exited and every changed body has been re-sealed.
fn rewrite(
    root: &Path,
    editor: &Editor,
    name: &str,
    source: &[u8],
    expansion: Expansion,
    vault: &Vault,
    recipients: Option<&Recipients>,
) -> Result<(), Error> {
    let plain = expansion.plaintext(vault, name)?;
    let temp = PlainTemp::new(name, root)?;
    let edited = (|| {
        temp.write(name, &expansion.wire(source, &plain))?;
        #[cfg(windows)]
        let editor_path = windows::editor_path(&temp.path);
        #[cfg(unix)]
        let editor_path = &temp.path;
        run(editor, editor_path.as_ref(), root, name)?;
        temp.read(name)
    })();
    let edited = temp.close(name, edited)?;
    let bytes = expansion.collapse(name, source, &edited, &plain, recipients)?;
    crate::writeback::Pending::recaptured(name, bytes, source).publish(root)
}

/// The temporary file's wire format: `\` doubles, and a literal `{{` takes one backslash.
///
/// It is not a third syntax — it never reaches the repository, where a body is base64. It is the
/// one editor round trip's encoding, and it is exactly invertible, including a plaintext that
/// ends in a backslash: the delimiter after it then has an even run before it, which the wire
/// rule reads as a tag.
fn encode_wire(plain: &[u8]) -> Vec<u8> {
    let mut wire = Vec::with_capacity(plain.len());
    let mut index = 0;
    while index < plain.len() {
        if plain[index] == b'\\' {
            wire.extend_from_slice(b"\\\\");
            index += 1;
        } else if plain[index..].starts_with(b"{{") {
            wire.extend_from_slice(b"\\{{");
            index += 2;
        } else {
            wire.push(plain[index]);
            index += 1;
        }
    }
    wire
}

fn decode_wire(wire: &[u8]) -> Vec<u8> {
    let mut plain = Vec::with_capacity(wire.len());
    let mut index = 0;
    while index < wire.len() {
        if wire[index] != b'\\' {
            plain.push(wire[index]);
            index += 1;
        } else if wire[index + 1..].starts_with(b"\\") {
            plain.push(b'\\');
            index += 2;
        } else if wire[index + 1..].starts_with(b"{{") {
            plain.extend_from_slice(b"{{");
            index += 3;
        } else {
            plain.push(b'\\');
            index += 1;
        }
    }
    plain
}

#[cfg(unix)]
type Session = tempfile::TempDir;
#[cfg(windows)]
use windows::Session;

/// A private file inside a private session directory. Editor-created sibling files inherit
/// the Windows directory's owner-only DACL and stay inside the POSIX directory's 0700 boundary.
struct PlainTemp {
    path: PathBuf,
    session: Session,
}

impl PlainTemp {
    fn new(name: &str, root: &Path) -> Result<Self, Error> {
        let base = env::temp_dir().canonicalize().map_err(|error| {
            Error::bare(format!("{name}: cannot resolve the temporary directory: {error}"))
        })?;
        let repository = root.canonicalize().map_err(|error| {
            Error::bare(format!("{name}: cannot resolve the repository: {error}"))
        })?;
        if crate::scan::folded_path(&base).starts_with(crate::scan::folded_path(&repository)) {
            return Err(Error::bare(format!(
                "{name}: choose a temporary directory outside the repository"
            )));
        }

        #[cfg(unix)]
        let session = {
            use std::fs;
            use std::os::unix::fs::PermissionsExt;

            tempfile::Builder::new()
                .prefix(".tuckin-edit-")
                .permissions(fs::Permissions::from_mode(0o700))
                .tempdir_in(&base)
                .map_err(|error| session_error(name, error))?
        };
        #[cfg(windows)]
        let session = {
            let mut nonce = [0u8; 16];
            getrandom::fill(&mut nonce).map_err(|error| session_error(name, error))?;
            let leaf = format!(".tuckin-edit-{:032x}", u128::from_ne_bytes(nonce));
            let dir = base.join(leaf);
            LocalPath::new(&dir).and_then(|path| path.check_private_publication()).map_err(
                |error| match error {
                    pulith::local::LocalError::PrivatePublicationUnavailable(_) => {
                        seal::private_unavailable(
                            name,
                            format!("{} cannot host a private editor session", base.display()),
                            "point TEMP and TMP to a local NTFS directory or use edit --seal",
                        )
                        .into()
                    }
                    other => session_error(name, other),
                },
            )?;
            Session::create(dir).map_err(|error| session_error(name, error))?
        };
        let path = session.path().join(name.rsplit('/').next().unwrap_or("plaintext"));
        let temp = Self { path, session };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if let Err(error) = std::fs::set_permissions(
                temp.session.path(),
                std::fs::Permissions::from_mode(0o700),
            ) {
                return temp.close(name, Err(session_error(name, error)));
            }
        }
        Ok(temp)
    }

    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), Error> {
        LocalPath::new(&self.path)
            .and_then(|target| target.publish_private_file(bytes, FileAdmission::Absent))
            .map(|_| ())
            .map_err(|error| {
                Error::bare(format!("{name}: cannot create the temporary plaintext: {error}"))
            })
    }

    fn read(&self, name: &str) -> Result<Vec<u8>, Error> {
        read_regular(&self.path, name, "temporary plaintext")
    }

    fn close<T>(self, name: &str, result: Result<T, Error>) -> Result<T, Error> {
        let path = self.session.path().display().to_string();
        let cleanup = self.session.close().map_err(|error| {
            Error::bare(format!(
                "{name}: cannot remove private editor session {path}: {error}; close programs using it, then remove it"
            ))
        });
        Error::after_cleanup(result, cleanup)
    }
}

fn session_error(name: &str, error: impl std::fmt::Display) -> Error {
    Error::bare(format!("{name}: cannot prepare the private editor session: {error}"))
}

fn run(editor: &Editor, path: &Path, root: &Path, name: &str) -> Result<(), Error> {
    let program = which::which(&editor.program).unwrap_or_else(|_| PathBuf::from(&editor.program));
    let status =
        Command::new(program).args(&editor.args).arg(path).current_dir(root).status().map_err(
            |error| {
                Error::bare(format!(
                    "{name}: cannot start {}: {error}",
                    editor.program.to_string_lossy()
                ))
            },
        )?;
    if !status.success() {
        return Err(Error::bare(format!("{name}: editor exited with {status}")));
    }
    Ok(())
}

/// The edited file no longer holds the seals it was given. Writing anything would be a guess
/// about which body belongs to which seal, so the source is left alone.
fn edited_seals(name: &str) -> Error {
    Error::bare(format!(
        "{name}: the editor changed the file's seals, not only a body; nothing was written"
    ))
}

fn editable(root: &Path, name: &str) -> Result<(), Error> {
    let first = name.split('/').next().unwrap_or_default();
    if is_git_metadata(first) {
        return Err(Error::bare(format!("{name}: no such editable repository file")));
    }
    match repository_entry(root, name)? {
        LocalObservation::File { .. } => Ok(()),
        LocalObservation::Missing => {
            Err(Error::bare(format!("{name}: no such editable repository file")))
        }
        other => Err(repository_kind(name, other.kind(), "file").into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_arguments_preserve_grouped_words_and_literal_operators() {
        let editor = Editor::parse("code --wait \"profile one\" &&").unwrap();
        assert_eq!(editor.program, "code");
        assert_eq!(editor.args, ["--wait", "profile one", "&&"]);
    }

    #[test]
    fn an_existing_editor_path_with_spaces_needs_no_compatibility_wrapper() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("editor with spaces");
        std::fs::write(&path, b"").unwrap();
        let editor = Editor::parse(path.to_str().unwrap()).unwrap();
        assert_eq!(editor.program, path.as_os_str());
        assert!(editor.args.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn native_editor_arguments_preserve_windows_path_separators() {
        let editor =
            Editor::parse(r#""C:\Program Files\Zed\zed.exe" --wait "profile one""#).unwrap();
        assert_eq!(editor.program, r"C:\Program Files\Zed\zed.exe");
        assert_eq!(editor.args, ["--wait", "profile one"]);
    }

    #[test]
    fn a_failed_edit_removes_its_private_session_and_preserves_the_error() {
        let root = tempfile::tempdir().unwrap();
        let temp = PlainTemp::new("home/secret", root.path()).unwrap();
        let path = temp.session.path().to_path_buf();
        temp.write("home/secret", b"private draft").unwrap();
        let error = temp.close::<()>("home/secret", Err(Error::bare("editor failed"))).unwrap_err();
        assert!(matches!(error, Error::Bare(ref text) if text == "editor failed"));
        assert!(!path.exists());
    }

    #[cfg(windows)]
    #[test]
    fn an_edit_error_and_a_cleanup_error_are_both_retained() {
        use std::fs::OpenOptions;
        use std::os::windows::fs::OpenOptionsExt;

        let root = tempfile::tempdir().unwrap();
        let temp = PlainTemp::new("home/secret", root.path()).unwrap();
        temp.write("home/secret", b"private draft").unwrap();
        let path = temp.session.path().to_path_buf();
        let file = OpenOptions::new().read(true).share_mode(0).open(&temp.path).unwrap();
        let error = temp.close::<()>("home/secret", Err(Error::bare("editor failed"))).unwrap_err();
        let Error::Cleanup { cause, cleanup } = error else { panic!("{error:?}") };
        assert!(matches!(*cause, Error::Bare(ref text) if text == "editor failed"));
        assert!(
            matches!(*cleanup, Error::Bare(ref text) if text.contains(&path.display().to_string()))
        );
        assert!(path.exists());
        drop(file);
        std::fs::remove_dir_all(path).unwrap();
    }

    #[test]
    fn the_wire_format_round_trips_plain_backslashes_and_tags() {
        for plain in [
            &b"a\\{{b"[..],
            &b"plain"[..],
            &b"{{x}}"[..],
            &b"tail\\"[..],
            &b"\\"[..],
            &b"\\\\{{{{"[..],
        ] {
            assert_eq!(decode_wire(&encode_wire(plain)), plain);
        }
    }

    #[test]
    fn a_trailing_backslash_does_not_hide_the_closing_tag() {
        let plain = b"tail\\";
        let wire = encode_wire(plain);
        let source = [b"{{#seal}}".as_slice(), &wire, b"{{/seal}}".as_slice()].concat();
        let spans = content::seal_spans(&source).unwrap();
        assert_eq!((spans.len(), spans[0].start, spans[0].end), (1, 9, 9 + wire.len()));
    }
}
