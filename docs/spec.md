# tuckin behavior specification

[简体中文](spec.zh-CN.md) · [Tutorial](../README.md) · [Architecture](architecture.md)

This document defines the current source tree's repository format, command effects, and observable failures. The tutorial teaches operations using this contract.

<a id="repository"></a>

## Repository and placement

Commands working on an existing repository search from the current directory up to the closest `tuckin.toml`. A missing marker continues the search. An unreadable marker, a nonregular marker, or exhaustion of the search produces `E-G1`. Configuration is UTF-8 TOML. Its optional top-level keys are `schema`, `map`, `ignore`, `data`, `identity_file`, and `recipients`. If present, `schema` is the integer `1`. Unknown fields in the configuration, map rows, and ignore rules fail with `E-G1`. Ordinary `edit tuckin.toml` only needs the regular marker and can open a configuration with invalid contents.

| Declaration | Rule |
| --- | --- |
| Source spelling | A repository-relative UTF-8 path with at least two segments. Empty, `.`, and `..` segments, absolute paths, and leading `~` are invalid. A segment starting with `@` may appear once, immediately below `home`, with at least one segment after it. |
| Map key | A root such as `home`, or a prefix with at least three segments beginning `home/@anchor/`. Match whole segments case-insensitively. The longest matching key governs the entry. |
| Platform row | Windows selects `win`. Linux and macOS select `linux` and `macos` first, then `posix` in the same row. Other non-Windows systems select `posix`. A missing platform value on the selected row fails with `E-A1`. |
| `dirs:NAME[/suffix]` | Resolve the platform directory and append the optional literal suffix. Names are `home`, `config`, `data`, `cache`, `programdata`, and `documents`. An unavailable requested directory produces `E-G1`. |
| `abs:PATH` | Start at the given absolute path. Shell and environment substitutions are absent. |
| Relative value | Resolve against the longest proper prefix key for the same platform. Root keys require `dirs:` or `abs:`. Relative values and `dirs:` suffixes require nonempty segments with neither `.` nor `..`. |

Append the unmatched source suffix literally. An anchored source requires a matching anchor key. If `map` is absent or empty, `home` maps to the home directory and `etc` maps to ProgramData on Windows or `/etc` on POSIX. A nonempty map supplies the full mapping table. The platform must be able to represent the translated path. Segments are limited to 255 UTF-16 code units on Windows and 255 bytes on POSIX. Windows additionally rejects its reserved characters, device names, and segments ending in period or space (`E-P1`).

Root names beginning with `.git`, as well as `tuckin.toml`, `tuckin.tags`, and `scripts`, are skipped by file discovery. Windows compares these names case-insensitively. Source directory links are never traversed. Entries eligible for deployment must be regular files. Case collisions and symbolic target collisions are rejected for the layout, using per-platform exclusions with no active tags for the portable target comparison. The current machine also resolves existing destination parents, including directory aliases. Equal resolved positions, an occupied position serving as the parent of another entry, positions inside the repository, and positions reserved for the identity are refused. A final existing target must be a regular file. A link or other nonregular object at that position produces `E-T1`.

CLI selectors use repository spellings. Both separators are accepted, leading `./` is removed, and `..` is rejected. A prefix selector matches whole path segments case-sensitively. Every supplied selector must match, and the union retains repository spelling order. Exact-file operations require a file spelling. Selection limits contents evaluated, with placement still validated across all admitted entries on the machine.

<a id="templates"></a>

## Admission and template data

`tuckin.tags` beside the marker is UTF-8. An initial BOM is skipped. Each line ends at its first `#`, then surrounding whitespace is removed. Empty lines contribute nothing. A missing file supplies no active tags. An unreadable or nonregular tags file produces `E-G1`.

Each `[[ignore]]` rule supplies `paths` and may supply one `platform` and a list of `tags`. A rule applies when its platform matches and all listed tags are active. Omitted conditions impose no restriction. `posix` matches any non-Windows platform. A path is excluded if any applicable glob matches its repository spelling, including in the script phase. A directory match applies to that spelling. Exclude descendants explicitly with a pattern such as `notes/**`.

`[data]` contains flat definitions: a string, integer, float, boolean, or a table with exactly one string member, `{ seal = "..." }`. A shared seal contains canonical single-line Base64 of binary age ciphertext; `""` is an unfilled placeholder. Its plaintext must be UTF-8 text. Use a local whole-file seal for binary secrets. Invalid Base64 or definition shape produces `E-G1` when loading data. Ciphertext is opened only when needed; an unused seal does not require an identity. An opened shared value that is not UTF-8 produces `E-R1`.

Override tables are named `@NAME`. Selection order is defaults, the current OS layer (`@windows`, `@linux`, `@macos`, or the current OS name), then active tag layers in file order. A layer applies once at its first position. A later layer replaces the entire definition, including its public/private classification. Missing layers contribute nothing. Arrays, dates, arbitrary nested tables, and invalid layer shapes produce `E-G1`.

A definition is identified by its data key and its original default or named layer. Effective names retain this origin. Values are not recursively rendered, and identical plaintext or ciphertext does not establish sharing. `{{name}}` references either a public scalar or a shared seal. `{ seal = "..." }` declares storage; `{{#seal}}...{{/seal}}` declares an independent local body. A seal block takes no data key.

A non-UTF-8 source, or a UTF-8 source without `{{`, is copied byte for byte. For a parsed text source Tuckin accepts scalar references, comments, and the following helpers. Missing input, unknown or unsupported syntax, and helper failures produce `E-R1`. Output is unescaped text from one rendering pass.

| Syntax | Meaning |
| --- | --- |
| `{{name}}` | Read a scalar from the effective data. |
| `{{env "NAME"}}` | Read a defined UTF-8 environment value. Use public values in templates. |
| `{{which "program"}}` | Resolve a program from the executable search path. |
| `{{join "a" "b"}}` | Join at least two arguments with the platform's path separator. |
| `{{quote name}}` | Encode the scalar's text as a canonical double-quoted JSON/TOML string. |
| `{{! comment }}` | Emit nothing. |

Helper arguments are bare data keys or string, integer, and boolean literals. A key can refer to any supported scalar. A run of `2n+1` backslashes immediately before `{{` emits `n` backslashes and literal braces; `2n` emits `n` backslashes and lets the current scope decide whether a tag starts here. An odd run quotes exactly one opening pair. Elsewhere backslashes are literal. Captured text is encoded with the inverse rule, including trailing backslashes before an active closing tag. Output introduced by a value or a helper is used as bytes. `quote` emits JSON string escaping, with DEL encoded as `\u007f`; it adds the surrounding quotes and performs no target-language parsing. Bare references, fixed text, `quote`, and `join` preserve a participating seal's privacy. Private arguments to `env` or `which` are refused before opening them or making the query. Scripts accept only ordinary whole public templates; any local seal, located or complete-document block, or shared sealed dependency is refused with `E-R1` before target publication, even if that seal is unfilled.

<a id="patch"></a>

## Text fragments and complete documents

`patch` captures a located value and supplies write intent. `record` captures a located value without replacing it in an existing target. Both use the same locator and body vocabulary. A body is literal text, a closed text template, or one exclusive local seal. An explicitly empty body is an empty value; a nonliteral template rendering empty produces `E-PA1` when evaluated for deployment.

| Declaration | Meaning |
| --- | --- |
| `{{#patch prefix="x="}}value{{/patch}}` | Manage the suffix of one matching line. |
| `{{#record prefix="x="}}value{{/record}}` | Collect that suffix without imposing it on an existing target. |
| Either role with boundaries and no `prefix` | Select the interval between those boundaries. |
| One argument-free root `{{#record}}…{{/record}}` | Keep a complete document; only its child patches change existing targets. |
| One argument-free root `{{#patch}}…{{/patch}}` | Manage the complete document, retaining child declarations for capture and seal selection. |

Without a complete root, only whitespace and comments may occur outside located declarations. Such a source requires an existing target. Complete roots must be the sole outer block, surrounded only by whitespace or comments. Their context is literal text and comments; dynamic expressions belong inside located children. Children are flat: a located fragment cannot contain another fragment. A seal may be its exclusive body. A root with `name` alone is invalid: located declarations need `prefix` or boundaries. Positional selector modes are unsupported.

In the context of an argument-free root, only `patch`, `record` and `seal` block openings and closings and Tuckin comments (`{{!…}}`, `{{!--…--}}`) are reserved. Invalid reserved declarations, including a direct seal child, produce `E-R1`. Every other opening remains literal, including `{{ key }}` and `{{#each items}}`. A literal opening does not consume the rest of an expression or mask a later reserved marker. Quote each reserved marker that must survive, e.g. `\{{#seal}}…\{{/seal}}`. Outside a complete root and in located bodies the ordinary template rules apply. No filename or data key changes the scope.

In a complete document a line child emits its prefix followed by its body. Keep indentation and the line ending in the surrounding context; do not duplicate the prefix there. A range child emits only its body. For example:

```handlebars
{{#record}}
theme=dark
{{#record prefix="zoom=" name="zoom"}}125{{/record}}
{{#patch prefix="font="}}mono{{/patch}}
{{/record}}
```

For an existing target, this source changes only `font=`. It does not restore a missing zoom line or impose the stored theme. For a missing target it emits the complete document, including all record bodies and current shared definitions. Plain whole-file text/templates and a whole-file seal remain whole-file declarations without a wrapper.

A block or comment starting after only spaces/tabs on its source line consumes one immediately following LF or CRLF as metadata. It never removes preceding indentation or a newline before its closing tag. Inline tag endings consume no newline. Source bodies and literal context otherwise retain their exact whitespace and endings.

| Boundary | Matching and position |
| --- | --- |
| `after` | Exact text; start after its bytes. |
| `before` | Exact text; stop before its bytes. |
| `after_line` | Unindented line prefix; start after that complete line, including its ending. |
| `before_line` | Unindented line prefix; stop at that line's beginning, before its indentation. |

`prefix`, boundaries, `insert_before` and `name` are nonempty string literals. Give at most one boundary unit per side. An omitted edge means the file's start or end; at least one edge is required without `prefix`. Identical boundaries of the same unit are invalid. Names are case-sensitive, unique across both roles, and use ASCII letters, digits, underscores and hyphens. Unknown arguments fail with `E-R1`.

Resolve the left boundary uniquely in the complete input, then the right uniquely in the remainder. Exact searches count overlapping occurrences. Line prefixes ignore leading ASCII spaces/tabs. LF separates physical lines; CRLF is one ending; bare CR is not a separator. A line prefix is nonempty, has no leading space/tab and contains no CR/LF. `after_line` requires a terminated marker; `before_line` may select an unterminated last line. Missing, ambiguous or out-of-order locations fail with `E-PA1`.

- Without `prefix`, the selected interval retains its boundary markers and may be empty. No indentation, line-ending conversion, punctuation or target-language parsing is added.
- With `prefix`, the boundary range must contain complete physical lines. One matching line retains indentation, prefix and ending; its suffix is the value. Multiple matches fail. No boundaries means the whole file is searched.
- Only patch permits `insert_before`: a missing line is inserted before one unique anchor in scope, inheriting its indentation and ending. An unterminated anchor uses the file's first ending, or LF. Neither prefix may start with the other. A prefix found inside another line prevents insertion. Several missing lines at one anchor follow source order. Record never inserts.

A line body cannot contain CR/LF. A nonempty interval body before `before_line` must end with LF. Empty is permitted there only when the left edge is a line start: file start, `after_line`, or exact `after` ending with LF. Invalid body shape fails with `E-R1`. Existing empty suffixes retain overwrite protection. Empty intervals may be collected as empty; missing lines cannot. Multiple empty interval owners at one position fail.

Edits locate against one original snapshot. They must be disjoint, retain locator markers, and locate successfully without another byte change on the candidate. Complete-document restoration additionally requires each selector to locate exactly the value emitted by its own child. Convergence alone does not establish this correspondence. Missing fragment-only targets, invalid locations, overlapping edits and nonconvergent candidates fail with `E-PA1`. Failure on an existing target never falls back to whole-file replacement. Publication still requires the original target digest to match.

Deployment records identify selector meaning: prefix, boundary units/text and omitted edges. Names, role, source order, wrapper, quote style, insertion fallback and observed offsets are not identity. Whole-file ownership has its own record. Adding a complete record wrapper grants no whole-file baseline or overwrite permission. Applying active patches preserves earlier passive record fingerprints; it does not confirm newly observed record values. A record-only existing target schedules no publication or permission repair. A root patch instead protects and confirms the whole document.

### Complete capture

`absorb --whole FILE` requires one exact admitted source and an existing target; it conflicts with `--seal` and `--rekey`. For fragment-only sources it captures each declared value, preserves the declarations and their references, and places the remaining target text in an argument-free root record. Existing whole-file sources remain whole-file sources. An existing complete root keeps its role.

Subsequent ordinary absorb of a complete document refreshes both its literal context and its child values. Capture quotes only openings active in that scope and encodes backslashes reversibly. It may normalize an older `\{{ key }}` in context to `{{ key }}` without changing the restored bytes. Apply and diff leave the source spelling alone. All child locations and inverses must succeed before any source publication; all private children must be filled first. Unfilled local/shared secrets fail with `E-E1`, and unusable locations or noninvertible values fail with `E-PA1`/`E-AB1`. There is no plaintext fallback. Non-UTF-8 context cannot be stored as text; use a whole-file seal or encrypt the non-text region first.

Complete recording is a current restoration source, not a historical merge base. Shared references restore their current definition. Apply does not refresh the saved context; absorb does. Existing partial targets receive only active patches, while missing complete targets use the full saved document. `--overwrite` chooses the source within that same write scope and never widens a record to whole-file ownership.

<a id="seals"></a>

## Seals and identities

### Representation and access

A local `seal` block takes no arguments and holds canonical single-line Base64 of binary age ciphertext. It occupies the entire source file or an exclusive patch/record body. Invalid local syntax or Base64 produces `E-R1`. Shared seals use the data representation above. An empty ciphertext body is unfilled, not an encryption of empty plaintext. Deployment needing either unfilled form fails with `E-E1`. Nonempty ciphertext may legitimately decrypt to empty bytes.

A local seal or any shared sealed dependency, including a passive record, makes the entire target private. Its content, digest and byte length are omitted from previews and Debug output. Patch locators and definition addresses remain public. An actual apply publication containing private content changes the summary's `bytes` value from an integer to `redacted`; counts remain numeric. A batch with no private publication retains a numeric byte total.

New ciphertext uses the nonempty list of valid age X25519 public keys in `recipients`, with duplicates collapsed. Missing recipients prevent new ciphertext. Opening existing ciphertext only needs a matching local identity. Resolve the identity by `AGE_IDENTITY_FILE`, then `identity_file`, then `~/.config/age/keys.txt`. A configured path is absolute or begins with `~/` followed by normal path components. `AGE_PASSPHRASE` supplies the passphrase for an existing passphrase-protected identity. Missing or unusable identity, missing or wrong passphrase, nonmatching identity, unfilled seal, and damaged ciphertext have distinct `E-E1` reasons. Private identities stay outside the repository and reserved destinations; public recipients may be committed.

`init --key` resolves the same identity location and creates a missing identity privately without replacement. An existing unusable file fails and is kept. If recipients are absent and the identity holds exactly one distinct key, it conditionally binds that public key in the configuration. Multiple distinct keys require explicit recipient policy. If recipients already exist, it reports local public keys and leaves policy unchanged. An identity created before configuration publication fails remains reusable. Changing the identity path or recipients does not migrate ciphertext or replace any private key.

Private publication creates or replaces the whole target with owner read/write access: `0600` on POSIX, a protected owner-access DACL on local NTFS. Known unsupported private publication fails with `E-P1` before target publication. Equal bytes with insufficient protection schedule a replacement when the source has write intent. A record-only existing target schedules none.

### Selecting and editing a definition

`--seal` requires exactly one repository file. `NAME` is resolved within that file:

| File | Selection |
| --- | --- |
| `tuckin.toml` | A data key selects its current effective definition. `@layer/key` selects an explicit layer. Omitting NAME selects the sole effective sealed definition; otherwise NAME is required. Explicit edit can create a missing default key or an explicitly named layer/key. A layer alone is not a writable definition. |
| Located source or complete document | `NAME` selects a unique patch/record name. Without a name the file must have one located child. A literal/local sealed body is edited there; a single-value binding forwards to its data definition. The fragment name need not equal the data key. |
| Whole-file source | Without a name, select its local seal or single-value binding. Generated multi-input text is not a writable definition. |

A fragment name selects a declaration within its source; a data key resolves a definition in the effective data layer. They need not have the same spelling. The same fragment name in different files establishes no sharing. Naming prefixes establish neither groups nor deployment scope. Renaming a data key does not rewrite consumer references or create an alias; update the intended references explicitly. Renaming a fragment alone does not change its locator identity.

A binding contains exactly one bare data reference or `quote` of one reference, optionally surrounded by fixed literal text and comments. It may occur in a whole source or a patch/record body. Capture removes fixed prefix/suffix bytes, then reverses the codec. Quoted capture accepts only the exact canonical spelling emitted by `quote`. Semantically equivalent alternate escapes are refused with `E-AB1`. Raw capture requires UTF-8. Repeated references, multiple inputs and helper computations such as `join`, `env` and `which` have no general inverse. Public non-string scalars retain forward rendering; ordinary absorb does not change their types.

| Operation | Input and effect |
| --- | --- |
| `add --encrypt PATH…` | Adopt exact regular targets into new independent whole-file seals, using recipients without opening an identity. |
| `edit FILE --seal[=NAME]` | Seal nonempty hidden terminal input or exact redirected stdin. For a shared binding, input is the definition value before quote and fixed affixes. |
| `absorb FILE --seal[=NAME]` | Use the selected deployed file or patch range as authoritative input. Reverse a shared binding and update its definition. `tuckin.toml` itself has no deployment target. |
| Either command with `--seal[=NAME] --rekey` | Encrypt the corresponding new input without opening old ciphertext; this may change plaintext. |
| `edit --rekey [PATH…]` | Preserve plaintext and rotate the selected ciphertext inventory, as defined below. |
| `absorb --rekey [PATH…]` | Recover selected active local/shared sealed values from current targets without opening old ciphertext. |

A filled seal updated without `--rekey` is opened to retain its ciphertext if plaintext is equal. Empty placeholders can be filled explicitly. Empty interactive/stdin input is refused without writing; target capture may supply a legitimate empty whole value or quoted empty string. The resulting selected patch must remain representable: a dynamic body cannot become empty and a line body cannot gain CR/LF. A raw empty shared patch therefore fails, while a quoted empty string is nonempty source output.

Shared edits preserve consumer references, report the actual definition in `tuckin.toml`, and do not deploy other consumers. Existing values are replaced by source span; new definitions use Tuckin's TOML editor. Unrelated comments and key spelling are retained, as are a BOM, a uniform CRLF style, and the absence of a final newline. Arbitrarily mixed newline styles are not promised. Ordinary `edit` opens declaration text; a shared seal is edited through explicit selection. Interactive local-seal editing uses a blocking `EDITOR`, a private temporary directory outside the repository, cleanup before successful ciphertext publication, and explicit cleanup on ordinary failures. A cleanup failure names the session path and a removal remedy, retaining any original error. Windows requires local NTFS and gives in-session editor copies an inheritable owner-only ACL. The editor must keep temporary copies inside that trusted session.

<a id="rotation"></a>

### Inventory, rotation, and recovery

With no paths, `edit --rekey` includes every sealed data definition in every layer, local seals under all declared mapping roots even when excluded from deployment, and native whole-file seal archives elsewhere in the working tree, including at its root. Git metadata, tags and scripts are excluded; directory links are not traversed. Other files or third-party `.age` files are not adopted by extension or matching content. An archive beginning with a recognizable whole-seal declaration but containing damaged syntax fails instead of silently disappearing from the inventory. Bytes no longer recognizable as a native declaration are outside that discovery guarantee.

Paths select source files or directory prefixes and their effective shared dependencies. Selecting `tuckin.toml` includes all its sealed layers. Dependencies are discovered without executing helpers or scripts. Every supplied selector must match an inventory path; a matched scope with no filled seals succeeds with zero work. An unfilled definition is skipped and counted. Identity location remains reserved. This operation reads no deployment targets.

A rotation opens and prepares all selected filled definitions before the first source publication. A preparation failure writes zero sources. Each actual source file is conditionally published once, preserving its original-content condition. Later I/O failure keeps and reports the completed prefix; there is no transaction over multiple files. Filled definitions receive fresh ciphertext even if plaintext is unchanged.

A two-stage key rotation maintains readability at each publication boundary:

1. Retain the old identity. Create the replacement at a different outside-repository identity path with `init --key`, then add its reported public key alongside the old key in `recipients`. Select the old identity and run `tuckin edit --rekey` to completion.
2. Select the new identity, remove the old recipient, and run `tuckin edit --rekey` to completion. Retire the old identity only after this succeeds.

The first stage's completed and uncompleted files remain readable by the old identity. After that stage completes, the second stage's entire working tree remains readable by the new identity. Switching identity before the first stage completes breaks this condition. Rekeying preserves plaintext, not ciphertext bytes, and does not change business passwords or revoke access to historical commits.

`absorb --rekey` instead takes current target values as recovery input. No paths means all active deployment entries, not the complete ciphertext inventory. Selected reversible consumers of one shared definition must supply identical decoded values. A missing shared consumer is tolerable only if another selected reversible consumer supplies that definition; a missing required local sealed target fails. Private generated text without an inverse fails. Absent usable plaintext or a matching identity cannot be repaired by creating a new key. Recovery does not claim to cover inactive layers or archives without target copies.

Explicit seal receipts use `sealed` or `unchanged`, the actual source path and the selected fragment name or data address. Rotation receipts use `rekeyed` paths, bounded to six samples on a terminal; a global rotation or a result writing other than one source file adds `definitions`, and skipped placeholders add `unfilled`. A target recovery reports written source files and shared addresses; recovery adds a `files` count when the number of selectors is not one or no source was written. Failed publication reports actual completed file count and the stopping path, never prepared-but-unpublished definitions.

<a id="deployment"></a>

## Planning and publication

`status`, `diff`, and `apply` share a plan. An existing byte range may be replaced if its contents match the last confirmed bytes or the user selects that exact source with `--overwrite`. A record is valid only under the current local key. A missing, unreadable, or unauthenticated record grants no overwrite permission. A whole-file source or complete record can create a missing target. A patch may insert a missing line when its locator admits insertion, or fill an empty interval between matched boundaries. Patch ranges are compared independently, so edits outside those ranges do not block deployment. Identical private plaintext with write intent may still need an owner-only access repair.

A blocked plan writes zero targets and starts no scripts. Publication checks for a free position for creation and the observed full-file digest for replacement. This also applies to `--overwrite`. The digest check and replacing rename are distinct operations. A failure after publication starts retains and reports the completed writes. Only declared destinations enter the plan.

Local records contain keyed fingerprints scoped to the repository, resolved destination, and managed range. Matching observations made by `apply` and successful publications can establish a record. Ordinary `absorb` records the values it successfully represents. Before attempting a target replacement, apply invalidates its old record. Source write-back uses the confirmation order defined below. If interrupted before the new record is saved, the next run treats differing bytes as unverified. `diff` and `status` only read records. Records live under `tuckin/deployments-v1` in the local data directory. `TUCKIN_STATE_DIR` may select an absolute base outside the repository. A managed destination cannot occupy that state tree.

`add` requires exact, mapped, non-metadata paths with existing regular targets and absent sources. It prepares the batch before publishing. Source writes use the digest of the source snapshot; a failed preparation publishes nothing, and a later publication failure keeps completed writes.

<a id="absorb"></a>

### Collecting shared changes

Ordinary `absorb` writes back literal whole files, representable patch/record bodies, and complete context. Filled local seals retain ciphertext when their plaintext is equal. Missing targets and unfilled seals in sources without a complete root are skipped, not interpreted as deletion; complete recording requires filled private slots. A missing target that leaves filled local ciphertext in place reports `unresealed`.

For a shared single-value binding, let S be the current definition rendered through that binding, T the observed target range, and B the authenticated fingerprint last confirmed for that target and locator. No previous plaintext is persisted.

| Observation | Effect |
| --- | --- |
| T matches B | Keep the definition; an unchanged old consumer must not overwrite a newer shared value. This case does not require opening S. |
| T = S | Keep the definition and confirm the observation. |
| S matches B, T differs | Capture T as a candidate for the original definition. |
| Missing B with T differing from S, or both S and T differ from B and from each other | `E-AB1`; choose authoritative input explicitly. |

Candidates are grouped by original definition, not by consumer path or text equality. Identical candidates coalesce; different candidates for one definition fail the entire preparation before source writes. A complex generated consumer is preserved when T matches B or its current rendered value; differing text with no admitted inverse fails with `E-AB1`.

After all candidates are prepared, publish each actual source once, then confirm associated target observations, including selected unchanged old copies. Unselected consumers retain their records. A partial publication or record failure reports completed writes; retries may conservatively require explicit selection. Absorb does not deploy other consumers, so a subsequent diff may show them pending. Repeating the same absorb cannot turn an unchanged old consumer into a rollback candidate.

Explicit `absorb FILE --seal[=NAME]` chooses the selected target as authoritative, bypassing baseline ambiguity. It encrypts at the resolved definition and leaves references intact. Without `--rekey` a filled old seal must still open; adding it permits replacement from trusted input without that old identity.

`absorb --seal` requires a source consumer with a target on this machine; `NAME` is the patch name. Use `edit tuckin.toml --seal=KEY` to supply a shared definition directly rather than searching for a target for the configuration file.

<a id="scripts"></a>

## Script execution

Scripts are regular files immediately under root `scripts/`. Admitted directories and nonregular entries are errors. The same ignore rules govern admission. Extension matching is case-insensitive.

| Extension | Dispatch |
| --- | --- |
| `.sh` / `.bash` | `sh` / `bash` |
| `.lua` | Standalone `lua` |
| `.ps1` | PowerShell 7 via `pwsh -NoProfile`, adding `-ExecutionPolicy Bypass` on Windows |
| `.py` | An absolute active virtual environment's Python 3 first, then `python3` and `python` from executable search, then local Python 3 installations reported by the Windows launcher |
| Other | Direct execution on POSIX. Windows accepts `.exe` and uses its command processor for `.cmd` and `.bat`. |

The explicit runtimes read the script file directly and are selected by extension independently of shebangs. On Windows the selected shells must handle native paths. A required runtime that cannot be resolved fails before file publication with `E-P1`. After file publication, scripts run in filename byte order in the repository root, with the invoking account's permissions and environment. A script failure stops execution and keeps effects already completed. File selectors leave the script phase enabled. `--no-scripts` skips even reading the scripts directory.

Internal interpreter probes have a five-second deadline and a 64 KiB combined stdout/stderr limit per process. Standard input is closed; timed-out or excessive probes are stopped and reaped, and their candidate is unusable. These limits do not apply to user scripts or editors.

A file named with the `gate-` prefix can reuse a successful run at the same repository position, resolved Git commit, script name, dispatch, and rendered bytes. Git identity is the actual SHA-1 or SHA-256 commit named by HEAD, including detached HEAD, loose or packed refs, and linked worktrees. A new commit on the same branch invalidates prior hits; another branch or detached HEAD at the same commit can reuse them. Unresolvable or oversized Git metadata disables caching, while a repository without `.git` retains a stable non-Git identity. Only misses need a runtime. New successes are recorded after the entire script phase succeeds. An unavailable, invalid, or unwritable cache can cause reruns. `TUCKIN_CACHE_DIR` can select a cache directory outside the repository. Ordinary scripts run on every enabled apply.

<a id="cli"></a>

## Commands and diagnostics

| Command | Scope and result |
| --- | --- |
| `init [--from SOURCE]` | Initialize an empty working directory. Plain `init` creates `tuckin.toml`. Only `--from` requires the `git` executable. It accepts a Git URL or local repository path, delegates cloning and credentials to Git, and validates the cloned layout before publication. `--from` and `--key` are mutually exclusive. |
| `init --key` | Use the nearest existing repository. Prepare the local identity and initialize or inspect recipient policy as described under [Seals and identities](#seals). |
| `status [PATH…]` | Emit `create`, `overwrite`, `repair`, `blocked`, or `unchanged` and a spelling per TSV row. Additional `?` rows list undeclared neighbors. A nonzero ignored count describes the full scan. |
| `diff [PATH…]` | Emit pending and blocked rows as TSV when redirected. Terminal output counts changes and samples up to six paths. No differences yield empty output. |
| `diff --patch PATH` | Preview one exact source. A textual preview is bounded to 24 body lines and 76 columns, with limits of 64 KiB and 4096 lines per side and 65,536 comparison cells after common edges are removed. It omits binary, sealed, and over-limit content. |
| `apply [--no-scripts] [--overwrite] [--list \| --patch] [PATH…]` | Publish files, then run enabled scripts. `--overwrite` requires exact file paths. Terminal output samples up to six completed publications. Redirected default output keeps `created`, `overwritten`, `unchanged`, and `bytes` (integer, or `redacted` after private publication). `--list` emits `create`, `overwrite`, or `repair` and the source path for each completed publication. `--patch` shows the bounded applied change for one exact file. On failure, any completed publications are reported on stderr. |
| `add [--encrypt] PATH…` | Adopt existing targets into new sources. |
| `edit [PATH…]` | Parse `EDITOR` into a program and arguments, append the file path directly, and do not evaluate the variable as a shell command. Windows uses native command-line quoting; POSIX uses shell-style lexical splitting. An existing complete executable path retains its literal meaning, including spaces. Ordinary editing defaults to `tuckin.toml`; `--rekey` alone without paths covers the full ciphertext inventory. See explicit seal operations above. |
| `absorb [PATH…]` | Collect target changes into sources, including both roles and complete context. Explicit seal modes are defined above. |
| `absorb --whole FILE` | Record complete target context while preserving existing write scope; one exact file, incompatible with seal modes. |

With no paths, `status`, `diff`, `apply`, and `absorb` select the entire admitted repository. Results go to stdout and diagnostics go to stderr. Success returns 0. A successful `diff` with differences, including blocked ones, returns 1. Usage and operation failures return 2. A coded diagnostic carries a subject and the fields `missing`, `current`, `why`, and `fix`. Some usage or I/O failures have an uncoded message.

| Code | Failure family |
| --- | --- |
| `E-G1` | Repository marker, configuration, tags, or data |
| `E-A1` / `E-A4` | Spelling, translation, or anchor shape |
| `E-I1` / `E-T1` | Conflicting placement or required regular position |
| `E-R1` / `E-PA1` | Source form or rendering, or a patch that cannot be located or applied |
| `E-AB1` | Irreversible target text, conflicting shared candidates, or insufficient baseline evidence |
| `E-E1` / `E-P1` | Seal or identity failure, or a missing platform capability |
