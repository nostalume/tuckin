# Working with existing files

[简体中文](operations.zh-CN.md) · [First steps](../README.md) · [Behavior specification](spec.md)

This guide describes Tuckin 0.3.0. Run commands from your dotfiles repository. Paths in commands name repository sources: `home/.config/demo/client.toml` usually deploys to `~/.config/demo/client.toml`. Platform mappings can change the destination without changing the command.

The repository holds what you want to keep. `apply` writes it to this machine; `absorb` brings this machine's changes back. Editing a source or collecting a value does not deploy it. The examples use demo files and fake values.

## Start managing a file

Choose how much of the file you want to own:

| Need | Method |
| --- | --- |
| Keep the whole file as it is | `tuckin add home/.config/demo/client.toml` creates a source from the existing target. |
| Keep a whole private file | `tuckin add --encrypt home/.config/demo/private.txt` creates an encrypted source. |
| Keep a few settings in an application-maintained file | Write a patch source for those settings. Other contents stay with the application. |

`add` needs a target that exists and a source that does not. Once the source exists, use `absorb` to collect later changes. Fragment-only sources need an existing target with the required markers. A complete record can restore a missing configuration.

Before creating ciphertext, configure recipients. For a new repository with no old secrets, `tuckin init --key` creates or reuses a private identity and sets up its public recipient when none is configured. When restoring an encrypted repository, restore its existing identity instead. A new key cannot open old ciphertext. Keep the identity and its backup outside Git; see [identity setup](spec.md#seals).

## Decide what to do with a difference

Inspect the selected file first:

```text
tuckin status home/.config/demo/client.toml
tuckin diff --patch home/.config/demo/client.toml
```

Diff exits with 1 when changes are pending, 0 when the selection is clean, and 2 on error. Private previews hide contents.

If the deployed file has the changes you want to keep:

```text
tuckin absorb home/.config/demo/client.toml
```

If the source has the changes you want to deploy:

```text
tuckin apply --no-scripts home/.config/demo/client.toml
```

Normal apply protects local changes that have not been collected. If you have reviewed them and deliberately want to replace them with the source, use the exact file path:

```text
tuckin apply --no-scripts --overwrite home/.config/demo/client.toml
```

First ownership of a differing file or patch range can need the same choice. Do not make `--overwrite` a routine option. `--no-scripts` skips setup scripts; file selection alone does not skip them. Apply does not restart applications or remove unrelated files.

Repeat the selected apply after deployment: it should report no further writes. Diff should then exit with 0. Use `apply --list` for every completed path, or `apply --patch PATH` for a bounded single-file change. Choose one output mode.

## Keep a setting even when it is missing

A line patch updates the text after a prefix. Add an insertion anchor if the line may not exist:

```handlebars
{{#patch prefix='"font_size":' insert_before='"theme":'}} 15,{{/patch}}
```

This inserts a missing font-size line before the unique theme line, then updates it on later runs. Several patches can use that same anchor; missing lines are inserted in source order. Indentation and the line ending come from the anchor, so do not write them in either prefix.

Here the target is a JSON object with another member after the inserted line. You supply the comma; Tuckin does not parse or repair JSON. Single-quoted arguments avoid escaping the double quotes in key names.

For repeated prefixes, add a scope. Use line boundaries to limit the search without spelling indentation or line endings:

```handlebars
{{#patch prefix="enabled =" after_line="[terminal]" before_line="[editor]"}} true{{/patch}}
```

This changes the terminal setting without changing an editor setting with the same prefix. Line boundaries ignore leading spaces and tabs and handle LF or CRLF. Missing or ambiguous markers stop the operation; `--overwrite` does not fix them. Use `after` and `before` when you need exact text positions, including inside a line. The [patch specification](spec.md#patch) defines the exact matching rules.

Use a multiline `range` body only when you want to own the whole interval, including any fields later added there. Keep line patches when neighboring fields should remain application-owned.

```handlebars
{{#patch after_line="[managed]" before_line="[local]"}}
theme = "dark"
zoom = 125
{{/patch}}
```

The marker lines stay; everything between them is replaced. Keep the body's final newline before a `before_line` marker. The body keeps the indentation and line endings you write.

Changing a locator changes which range you manage. If the target already matches, normal apply can confirm the new range; otherwise compare and choose which copy to keep. Renaming a patch does not change its range or baseline.

<a id="complete"></a>

## Save complete context without owning every setting

There are two independent choices: what to keep for restoration and what to change in an existing file. A complete record keeps the file; its patch children select the writes. You do not need to turn every setting into a patch.

Start with a patch source for the settings you want to enforce. Declare any sensitive values as named local seals or shared bindings before saving the rest. Use `record` for a private value supplied by the application that should be collected but not enforced:

```handlebars
{{#record name="auth" prefix='"token":'}}{{#seal}}{{/seal}}{{/record}}
{{#patch prefix='"theme":'}} "dark",{{/patch}}
```

This example needs an existing JSON file with both fields on their own lines. The local seal stores the entire token suffix, including its quotes and punctuation. To share only the decoded token instead, use a shared definition and a body such as ` {{quote api_token}},`.

Fill the private slot from the trusted target, then save the complete file:

```text
tuckin absorb home/.config/demo/client.json --seal=auth
tuckin absorb --whole home/.config/demo/client.json
tuckin diff --patch home/.config/demo/client.json
```

The second command creates a complete record root and keeps the child declarations. It refuses missing or ambiguous locations and unfilled secrets before writing sources. Undeclared content is public literal context, so declare every secret you intend to protect first. Private previews omit contents. The first preview may report `repair` when the existing file needs owner-only access; `apply --no-scripts FILE` installs that protection.

For existing targets, apply enforces only theme. Ordinary absorb collects both declared values and all remaining context. It preserves shared references and unchanged ciphertext. If the file is missing on another machine, apply restores the complete context and current definitions, then validates that every selector finds its own emitted value. Initialize an application file first only when the source remains fragment-only.

A clean diff means there are no pending writes; it does not mean the saved record includes every application change. Use absorb to refresh it. To manage the entire document on every apply, use an argument-free root patch instead of root record. Whole-file local-edit protection still applies. Switching roots is an explicit change of write scope, not a merge policy.

### Keep expressions for another program

Suppose another program reads `{{ env("HOME") }}` when it starts. Save this source as `home/worker.conf` in a test repository with no existing target.

```handlebars
{{#record}}
sources = ['{{ env("HOME") }}/projects']
{{#patch prefix="threads = "}}4{{/patch}}
{{/record}}
```

Run `tuckin apply --no-scripts home/worker.conf`. The new file contains the original expression and `threads = 4`. On later runs only the thread count is managed. Run `tuckin absorb home/worker.conf` to refresh the saved context. Use an argument-free `patch` root for a file you want to manage in full, even if it has no child declarations.

Inside a located value or an ordinary template, write `\{{ home }}` to pass through `{{ home }}`. In context, escape only conflicting markers such as `\{{! keep me }}`. If the next program evaluates the resulting file as a template, keep credentials in a separate non-templated input. Tuckin's `quote` does not disable that later evaluation.

## Use one private value in several files

Store the value once and reference it where needed. Add a definition to the existing `[data]` table in `tuckin.toml`:

```toml
[data]
api_token = { seal = "" }
```

For a TOML client whose target already has a `token =` line, put this in `home/.config/demo/client.toml`:

```handlebars
{{#patch name="auth" prefix="token ="}} {{quote api_token}}{{/patch}}
```

In another source, `home/.config/demo/token.txt`, put:

```handlebars
{{api_token}}
```

The first consumer gets a quoted string; the second gets the raw value followed by the source's final newline. `quote` supplies string escaping for JSON or TOML without reading either language's structure. Both targets become private.

Choose one way to fill the definition. To enter a value directly:

```text
tuckin edit tuckin.toml --seal=api_token
```

Enter the raw value at the hidden prompt, without surrounding quotes. Empty input is rejected. Redirected stdin is also accepted, byte for byte; a shell-added newline becomes part of the value.

To use a trusted deployed value instead:

```text
tuckin absorb home/.config/demo/client.toml --seal=auth
```

`auth` is the patch name. Tuckin follows its reference to `api_token`, removes the fixed space and reverses `quote`, then encrypts the result at the definition. It leaves the reference in place. Capture requires the quoted spelling that `quote` emits; an equivalent but differently escaped string is refused.

Deploy the consumers when ready:

```text
tuckin apply --no-scripts home/.config/demo/client.toml home/.config/demo/token.txt
```

Apply can protect a differing existing target; use the earlier comparison and choice procedure. Sharing follows references, not matching text. Give unrelated secrets different definitions even when their current values happen to be equal.

<a id="composed"></a>

## Keep independent connections and shared credentials together

Consider two sync connections, documents and photos. Each has a client profile
and a password file read by a local service. The service keeps both connections
in one configuration and updates other settings itself. These are demonstration
files; no sync application or server needs to run.

Decide three things separately:

| Question | Choice in this example |
| --- | --- |
| What must be available for restoration? | Complete client and service configurations, plus both password files. |
| What may apply change in an existing file? | The complete client profiles and password files; only the declared usernames in the service configuration. |
| Which positions use the same value? | Each connection's client and service use its definitions. Documents and photos have separate definitions. |

Use the repository and recipients configured earlier, with fake values only.
Create `home/.config/sync-demo` in the repository and the corresponding target
directory `~/.config/sync-demo`. Start with this **target** at
`~/.config/sync-demo/service.toml`:

```toml
[documents]
username = "documents-demo"
password-file = "documents-password.txt"
[photos]
username = "photos-demo"
password-file = "photos-password.txt"
[local]
scan-interval = 30
```

Add four definitions to the existing `[data]` table in `tuckin.toml`:

```toml
[data]
documents_sync_username = { seal = "" }
documents_sync_password = { seal = "" }
photos_sync_username = { seal = "" }
photos_sync_password = { seal = "" }
```

Names express the connection, purpose, and field. A data key is repository-wide;
a fragment name is local to one source. This is a naming convention, not extra
syntax or a credential-group feature. Public usernames can be ordinary strings
instead of seals when they do not need confidentiality.

Write this **source** at `home/.config/sync-demo/documents.toml`:

```handlebars
{{#patch}}
{{#patch name="username" prefix="username ="}} {{quote documents_sync_username}}{{/patch}}
{{#patch name="password" prefix="password ="}} {{quote documents_sync_password}}{{/patch}}
{{/patch}}
```

Create `home/.config/sync-demo/photos.toml` from the same source, replacing
`documents_sync_` with `photos_sync_`. Keep its fragment names `username` and
`password`: the file path already identifies the connection. The root patch
owns the whole client profile, so do not use this form for a file whose other
settings must remain application-owned.

Create `home/.config/sync-demo/documents-password.txt` with:

```handlebars
{{documents_sync_password}}
```

Create `home/.config/sync-demo/photos-password.txt` with:

```handlebars
{{photos_sync_password}}
```

Keep one final LF in each password source for this example. The definition is
the password alone; `quote` adds client syntax, and the raw file adds its own
newline. Tuckin does not trim either representation.

Write these two declarations at `home/.config/sync-demo/service.toml`:

```handlebars
{{#patch name="documents_username" prefix="username =" after_line="[documents]" before_line="[photos]"}} {{quote documents_sync_username}}{{/patch}}
{{#patch name="photos_username" prefix="username =" after_line="[photos]" before_line="[local]"}} {{quote photos_sync_username}}{{/patch}}
```

The section lines scope the repeated `username =` prefixes. They are text
markers, not a TOML key query. Fragment names select operations; they do not
locate the target text. Both names must be distinguishable within this source.

Fill the definitions through the client fragments:

```text
tuckin edit home/.config/sync-demo/documents.toml --seal=username
tuckin edit home/.config/sync-demo/documents.toml --seal=password
tuckin edit home/.config/sync-demo/photos.toml --seal=username
tuckin edit home/.config/sync-demo/photos.toml --seal=password
```

Enter `documents-demo` and `photos-demo` at the corresponding username prompts,
matching the existing service file. Use fake passwords at the other prompts.
Each receipt names its actual definition, such as
`data.documents_sync_password`. No target has changed yet.

Save the service's complete context, then deploy all five sources:

```text
tuckin absorb --whole home/.config/sync-demo/service.toml
tuckin apply --no-scripts home/.config/sync-demo
tuckin diff home/.config/sync-demo
```

Absorb puts a root record around the service source, retaining both bindings.
Apply creates the clients and password files and privately protects the service
file. A second apply should write nothing; diff should exit with 0. Passwords
are not shown in previews. If this example starts with differing client or
password targets, use the earlier comparison procedure before replacing them.

To change only the documents password:

```text
tuckin edit home/.config/sync-demo/documents.toml --seal=password
tuckin apply --no-scripts home/.config/sync-demo/documents.toml home/.config/sync-demo/documents-password.txt
```

The edit follows the reference to `documents_sync_password`. Apply reaches
only the selected consumers. Photos stays unchanged even if both passwords
previously happened to be equal. To change a documents username, select
`--seal=username`, then apply its client and the shared service configuration.
Reload a real application's credentials separately when it requires that.

If the documents client was changed directly, collect it with ordinary absorb
when the deployment history identifies that change. To choose that copy
explicitly, use:

```text
tuckin absorb home/.config/sync-demo/documents.toml --seal=password
tuckin apply --no-scripts home/.config/sync-demo/documents-password.txt
```

This updates the shared definition, not a second password inside the client
source. Two independently changed consumers with conflicting values require
that explicit choice; there is no last-writer guess or automatic fan-out.

Now change the target service's `scan-interval` from 30 to 60. Diff remains clean
because this setting has no write intent. Apply preserves it, but the saved
record still says 30 until you collect the file:

```text
tuckin absorb home/.config/sync-demo/service.toml
```

After collecting, a missing service file restores with 60 and the current
credential definitions. Existing targets still receive only the two username
patches. On another machine, restore the repository and identity, then apply
`home/.config/sync-demo` to create all five files. Tuckin restores configuration;
it does not establish external accounts or start the applications.

If a section marker is renamed or repeated, update the locator or restore the
intended layout. An `E-PA1` failure does not fall back to full replacement.
Before complete capture, declare any additional sensitive fields as well;
unrecognized secrets in literal context are not encrypted automatically.
Preparation errors write no files, while later publication failures can leave
completed writes. Shared definitions do not make the files one transaction.

## Collect changes from several consumers

After changing a managed target, ordinary `absorb PATH` collects changes the source can represent. For a simple shared reference, it updates the definition and keeps the reference. Deployment records prevent an unchanged old consumer from replacing a newer definition. Other consumers change only when you apply them.

If consumers have been independently changed to different values, or there is no record establishing which copy changed, choose the trusted input with `absorb FILE --seal=NAME`. Alternatively, enter the value with `edit tuckin.toml --seal=KEY`. A separately edited consumer remains protected by apply until you review it and choose an exact overwrite.

For raw files, fixed text and line endings must match the source. Tuckin does not trim values. Prefer collecting a quoted scalar when a password file's CRLF should not become part of the password. Templates computed from several inputs have no general reverse operation; change their definitions instead.

## Keep a private value that is not shared

Use a whole-file seal for a private file, or a local seal for an independently managed text range. For example, if the target has these two unique comment markers:

```handlebars
{{#patch name="private" after_line="# private:start" before_line="# private:end"}}{{#seal}}{{/seal}}{{/patch}}
```

Fill it with `tuckin absorb FILE --seal=private`, using that source's path for `FILE`. It captures the lines between the markers, including their endings; the marker lines stay. A local seal owns its entire body; a data definition is useful when the value needs references or a separate text encoding such as `quote`.

To edit an encrypted whole file, run `tuckin edit home/.config/demo/private.txt`. Set `EDITOR` to a trusted program that waits, such as `code --wait`. Tuckin opens a protected temporary plaintext file; Windows requires local NTFS. Ordinary edit also expands local seals inside a valid patch source in that protected session and encrypts changed bodies again when you save. This lets you edit a private multiline range without piping its contents through a shell.

Shared data references stay as references in the editor. Use `edit FILE --seal=NAME` to select one value without opening an editor, or `edit tuckin.toml --seal=KEY` to update its definition directly. A broken source can still open as text for repair; ciphertext is not expanded when its source layout cannot be read.

## Restore files or change keys

Restore the repository and its identity separately. Initialize application files needed by fragment-only sources before applying. Machine-specific authorization may need to be done again. Without Git, unpack a repository snapshot and run `tuckin status`; only `init --from` requires Git.

Changing `identity_file` selects a local private key. Changing `recipients` selects who can open newly written ciphertext. Neither rewrites existing seals.

| Goal | Method |
| --- | --- |
| Change a password or token | `edit FILE --seal[=NAME]`, or collect a trusted value with `absorb FILE --seal[=NAME]`, then apply its consumers. |
| Change encryption keys while keeping values | Follow [two-stage rotation](spec.md#rotation), using `tuckin edit --rekey`. Without paths it includes inactive data layers, ignored sources, and native archives. |
| Recover after losing a key | Configure replacement recipients, then use `absorb FILE --seal=NAME --rekey` with a trusted readable target. This takes the target value without opening the old ciphertext. |

Keep old and new identities through rotation. Lost-key recovery requires a readable copy; generating a new key alone cannot recover a secret. `edit --rekey` preserves repository plaintext, while `absorb --rekey` takes deployed values and can change it.

## When a command stops

| Problem | Next action |
| --- | --- |
| Apply protects a local change | Compare it, then absorb to keep the target or choose an exact overwrite to keep the source. |
| A patch cannot find its range | Check that the target exists and its prefixes or markers match uniquely. Restore the intended layout or revise the locator. |
| Absorb cannot reverse a value | Select a trusted simple binding or edit its definition. Check fixed punctuation, line endings, and canonical quoting. |
| A seal is unfilled | Fill it with explicit edit or absorb; ordinary absorb skips unfilled bodies. |
| An identity is missing or unusable | Restore it or use trusted-target recovery. Do not replace the file blindly. |
| Private contents are unchanged but status says `repair` | Apply to restore owner-only permissions; this does not mean damaged ciphertext. |

Collecting values prepares source updates before writing them. A preparation failure writes none; later I/O failures can leave completed writes. Read the reported paths before retrying. Commands do not provide a transaction across all files.
