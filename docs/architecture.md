# tuckin architecture

[简体中文](architecture.zh-CN.md) · [Tutorial](../README.md) · [Behavior specification](spec.md)

## Ownership and definitions

A repository connects source spellings, definitions and machine destinations. A source owns either an entire target or ranges identified by text locators. A definition supplies the text for those owned bytes. Local definitions live in source bodies; shared definitions live in `tuckin.toml`. Sharing changes where a value is maintained, not which files a selected apply may deploy.

These identities serve different roles:

| Identity | Meaning and lifetime |
| --- | --- |
| Source spelling | The stable repository-relative name used by selectors and mapping. |
| Data address | A key plus its original default or named layer. Effective-name lookup retains this address when layers override each other. Equal values never merge addresses. |
| Source span | A byte range in one read of a source. It locates a replacement, but is not a persistent definition ID. Publication carries the digest of that read. |
| Target position and locator | The resolved machine file and its owned range. Deployment records attach here, independently of the source definition and Git revision. |

A shared value can feed several targets, each with its own format, locator and baseline. Conversely, generated text can depend on several definitions without becoming one writable value. Keeping dependency and invertibility distinct lets Tuckin render expressions without pretending it can reverse arbitrary computations.

Restoration coverage, existing-target write scope and value sharing are independent relations. A complete record can restore the whole document while only its patch children change an existing target. Each child can resolve to a different shared definition, and each definition can feed consumers in other files. Several connections therefore need only separate data addresses and scoped locators, not a credential-group object. File-local fragment names provide explicit edit/capture selection; they are neither data addresses nor target locators. Shared value maintenance never widens a selected deployment batch or makes its files one transaction. The [combined workflow](operations.md#composed) demonstrates these relations together.

## Objects and forward flow

```mermaid
flowchart TD
    Config["Configuration source + machine tags"] --> Repo["Repo: mapping and admitted entries"]
    Config --> Data["Data: definitions + effective-name index"]
    Tree["Source tree"] --> Repo
    Repo --> Entry["Entry: source spelling + translated target"]
    Entry --> Place["Resolved target position"]
    Entry --> Source["Source form + admitted AST"]
    Data --> Renderer["Renderer + lazy Vault"]
    Source --> Renderer
    Renderer --> Result["Bytes or deferred document + privacy"]
    Place --> Item["Item: verdict + candidate + publication condition"]
    Result --> Item
    Target["Opened target"] --> Item
    Records["Authenticated range records"] --> Item
    Item --> Preview["status / diff"]
    Item --> Admit["Selected batch admission"]
    Admit --> Publish["Pulith conditional publication"]
    Publish --> Receipt["Actual apply receipt"]
    Publish --> Records
```

[Configuration](../src/config.rs) retains the declaration text along with parsed policy. [Data](../src/data.rs) owns all original scalar/sealed definitions and an effective-name index. Choosing a platform or tag definition selects the whole value and its privacy; it does not flatten away origin or construct a second writable copy.

[Repo](../src/scan.rs) owns the root, mapping table, admitted entries and machine inputs for a command. [Spelling and mapping](../src/spell.rs) keep repository names distinct from machine paths. Placement resolves existing destination parents and rejects aliases, parent-file conflicts and reserved positions across admitted entries. Content selection narrows evaluation, while placement still uses the complete admitted layout.

[Content](../src/content.rs) admits a closed Handlebars AST and classifies whole text, local seals, located fragments and complete documents. Its [renderer](../src/content/render.rs) evaluates those admitted nodes directly. A `Product` carries bytes and privacy together. Concatenation, `quote` and `join` retain participating private input; `env` and `which` require public query arguments. Script admission also requires public dependencies before opening them. The output is never recursively rendered.

Patch selectors separate ownership from boundary units. `Line` owns one suffix or a missing-line insertion; `Range` owns an interval. Each `Boundary` is exact text or a `LinePrefix`. `Bounds` resolves the left edge first and the right edge in the remaining input. One target byte view owns a lazy line index per immutable snapshot; the post-splice snapshot gets its own index.

Preparation keeps each declaration with its admitted `Cow<[u8]>` body. Location requires no decryption and returns retained marker ranges plus `Existing`, `EmptyRange`, or `MissingLine`. Those states supply overwrite authority, capture capability and insertion formatting directly. Existing empty suffixes must not become missing values. Forward planning and reverse collection consume the same location; only their permitted effects differ. Body admission is shared by deployment and explicit consumer writes, while a direct data-definition edit does not scan all consumers.


A `Binding` describes one effective key, optional fixed text, and raw or quoted encoding. Resolving that key reaches the original data address. Its render/capture pair is deliberately partial: canonical quoted text round-trips, alternate spellings do not. `Capture::Local`, `Shared` and `Generated` give write-back the source's actual capability instead of a separate writable flag. The parser and text locators remain shared between forward planning and reverse collection.

`SourceLayout` carries the validated source shape, writable spans and capture capabilities; local seal positions derive from it. A known equal plaintext baseline retains ciphertext; no baseline requests fresh encryption. Source opening and target recovery determine their own baseline authority. Planning uses the renderer's vault, and conditional source publication shares one pending-write owner.

[Vault and recipients](../src/seal.rs) separate opening existing ciphertext from choosing public keys for new ciphertext. Cloned vaults share one lazy identity result within a command. The renderer caches each opened shared definition by address. Unreferenced seals do not open; caches die with the command. Local seals retain their own source positions and use the same cryptographic mechanism.

[The planner](../src/plan.rs) combines source results, resolved positions and opened targets. An `Item` carries candidate bytes, verdict, privacy and a publication condition. A line selector owns its suffix; a range selector owns its interval. All patch edits locate on the same target snapshot and must preserve their locators and converge on the candidate. The full observed file digest guards replacement, even when only one range is owned or overwrite was explicit.

[Reports](../src/out.rs) project this plan, while [publication](../src/commit.rs) records actual outcomes. A comparison view and script cache provide no write permission. Private candidates bypass detailed previews and use private publication; actual private writes redact the summary's byte count. Debug projections omit private bytes, content fingerprints and lengths.

## Recording and write scope

Recording and deployment are projections of one admitted layout. A located declaration carries a role, selector, body, capture capability, writable span, opening tag span and body span. `Patch` supplies write intent and capture; `Record` supplies capture only. A complete `Document` retains literal parts and references to those same declarations. Its root role decides whole-document ownership; a record root leaves existing-target ownership with active patch children.

The reader derives lexical scope from its block stack. Ordinary templates and located bodies admit expressions. Between children the reader puts decoded bytes directly into `Part::Text`, skipping comments. Only references in admitted templates contribute shared dependencies. Seal bodies have their own boundaries and validation. The private editor reuses the same pairing with escaped plaintext before re-admitting the encrypted result. Capture uses the same opening rule and copies saved headers by span. No step interprets the target language.

Line location returns both the value suffix and the reconstruction extent including its prefix. Complete capture consumes that extent once, retains indentation/endings as context, and reinserts the declaration. Literal encoding is reversible, including template openings and backslashes at active tag boundaries. Only root → located child → exclusive seal nesting is admitted.

The planner reads target presence before choosing complete materialization or partial application. Existing partial targets evaluate only active bodies; passive ciphertext remains closed. Privacy is derived from all dependencies, including passive records, so an active public edit cannot expose their surrounding text. A record-only existing target has no publication or ACL-repair effect. Updating an active patch copies previous passive fingerprints instead of blessing newly observed values.

A missing complete target materializes all parts and carries emitted value ranges. The shared locator must find exactly those ranges before a candidate can publish. This prevents a convergent selector from silently pointing at a different occurrence. Existing-target location failure has no complete-document fallback. Whole ownership continues to use its separate authenticated file slot.

Write-back collects all located values, groups shared-definition candidates and reconstructs literal context around admitted declarations. It refuses unfilled private children before complete capture; there is no plaintext fallback. `absorb --whole` changes a fragment-only source into a complete record without changing write scope. Ordinary absorb refreshes complete sources; apply never writes them back. Explicit seal selection, private editing and inventory rotation traverse both roles through the same layout. No plaintext snapshot database, target-language parser or generic merge layer is introduced.

## Reverse flow and one writer

```mermaid
flowchart LR
    Source["SourceLayout + source snapshot"] --> Capability["Local / shared binding / generated"]
    Target["Target range + authenticated baseline"] --> Capture["Admitted capture"]
    Capability --> Capture
    Capture --> Candidates["Candidates grouped by original address"]
    Candidates --> Prepare["One prepared write per actual source"]
    Prepare --> Publish["Conditional source publication"]
    Publish --> Confirm["Confirm associated target observations"]
```

[Write-back](../src/writeback.rs) owns candidate admission and publication order. Ordinary absorb compares a binding's current output, target range and authenticated baseline. An unchanged old consumer cannot overwrite a newer definition. A locally changed consumer can propose a value when the current definition still matches its baseline. Unknown or diverged histories need explicit input selection. Generated consumers can be kept when unchanged or already equal, but receive no inferred inverse.

[SharedUpdates](../src/writeback/shared.rs) groups values by original address. Equal candidates coalesce; conflicting candidates stop preparation. It computes actual changed values before building an editing tree. Existing values use source spans; insertion alone materializes a mutable document from that same tree. One conditional `tuckin.toml` write retains unrelated comments without parsing the output again. The TOML editor interprets Tuckin's own configuration only; it does not parse application configuration formats. Local body changes are grouped by their source files. Consumer references and format syntax remain declarations.

All selected candidates must be representable before source publication begins. Associated target records are confirmed after the relevant source writes succeed. Selected unchanged observations can also be confirmed, while unselected consumers keep their earlier records. Updating shared data does not deploy those consumers or erase their ability to prove that an old target was unchanged. Repeating absorb therefore cannot roll back a newly collected value from an untouched copy.

Explicit seal operations [resolve one selection](../src/writeback/secrets.rs) before taking input. A fragment name can forward through a binding to an independently named data key. Source input is the raw definition value; target input passes through capture. Ordinary `edit` opens declarations so malformed configuration remains repairable. Interactive local-seal editing instead expands a source into a private session and conditionally publishes ciphertext after cleanup.

## Ciphertext maintenance and recovery

[Maintenance](../src/writeback/maintenance.rs) discovers ciphertext ownership separately from the machine's deployment view. It reads every data layer, declared source roots regardless of deployment exclusions, and self-describing whole-seal archives elsewhere. Metadata and directory links keep their existing boundaries. File selection follows dependencies without running helpers; global rotation does not read targets. There is no persistent secondary inventory or registry of aliases.

`edit --rekey` opens and prepares the selected inventory before publishing any source. A two-stage recipient transition preserves old-key readability during its first stage and new-key readability during its second. `absorb --rekey` has a different input authority: selected deployed plaintext. It can recover reversible bindings without an old identity, but cannot invent missing plaintext or establish which conflicting consumer is newer. The [specification](spec.md#rotation) defines the exact coverage and failure rules.

A file is the publication boundary. Preparation failures write no sources or targets; later publication failures retain a completed prefix. A fresh invocation starts from new observations. Content digest admission does not freeze the namespace or make multiple file writes atomic. Directory resolution, identity backup and external programs keep their own lifetimes; Tuckin does not absorb every environmental invariant into its model.


## State, resources, and Pulith

[Deployment records](../src/state.rs) contain keyed range fingerprints, not old plaintext. One repository-scoped edit session coordinates apply and absorb. A file's authenticated record is loaded once during comparison. Target publication invalidates its previous record before replacement, then confirms from the actual outcome. A missing or invalid record grants no overwrite authority. A source write carries the digest of its input snapshot; creating an identity is private and create-only. Initial recipient binding is a separate conditional configuration write, so a key created before a later failure remains reusable.

Tuckin chooses managed positions, definitions, candidate bytes, policies and receipts. Pulith owns local object observations, opened-file capabilities, temporary staging, conditional file publication, record storage and private-access mechanisms. Source-side grouping and baseline decisions remain Tuckin's responsibility. A new shared field does not require a second filesystem abstraction.

Interactive editing has one private session lifetime. On Windows, Tuckin's adapter owns cleanup immediately after creating the directory, establishes an inheritable owner-only DACL on local NTFS and verifies it through the held directory handle. Pulith publishes the initial private draft. Tuckin reads the returned draft, explicitly cleans the session on success or ordinary failure, then conditionally writes ciphertext. Cleanup failures retain the original failure and identify the residue for removal. A trusted editor must keep temporary copies in that session.

## Scripts and cost boundaries

The [script phase](../src/scripts.rs) has its own ordered list derived from repository admission and public templates. Extension determines dispatch. [Gate records](../src/gate.rs) partition by repository position and resolved commit, including worktree and packed references; unresolved Git metadata gives no hits. They can remove cache hits before runtime lookup. Remaining runtimes and temporary products are prepared before target publication. Internal probes own their child process and pipes within a deadline and output budget, independently of user script lifetimes. Execution follows the file phase with the caller's authority. A failure preserves earlier effects, and gate successes are stored only after the whole phase succeeds. The deployment edit session ends before scripts run.

The work follows selected content and output size. Shared definitions open at most once per command, identity parsing is shared, and candidate merging produces at most one write per actual source. Unchanged ciphertext is retained outside explicit rotation. Global inventory work can grow with the working tree; normal per-file evaluation does not open unrelated source contents. Previews are bounded independently of file size. No decrypted cache or plaintext baseline survives the command.

For a change to this flow, use the native gates:

```text
cargo +1.88.0 fmt --all -- --check
cargo +1.88.0 clippy --locked --all-targets -- -D warnings
cargo +1.88.0 test --locked
cargo +1.88.0 test --release --locked --test perf -- --ignored --nocapture
```

Engine tests cover parsing and patch behavior; CLI tests observe actual files, ciphertext retention, shared conflicts, repeated collection and recovery. Performance tests bound representative file workloads. Finite or symbolic design models establish only their modeled laws; they do not prove cryptographic or operating-system behavior. The [specification](spec.md) owns syntax, selection, diagnostics and observable effects.
