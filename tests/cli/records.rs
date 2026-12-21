use super::*;

#[test]
fn independent_connections_with_equal_passwords_keep_their_own_shared_definitions() {
    let f = fixture_with(concat!(
        "[data]\n",
        "documents_sync_password = { seal = '' }\n",
        "photos_sync_password = { seal = '' }\n",
    ));
    let (_keys, identity) = f.prepare_seals();
    let source = concat!(
        "{{#patch}}\n",
        "{{#patch name=\"password\" prefix=\"password =\"}} ",
        "{{quote documents_sync_password}}{{/patch}}\n",
        "{{/patch}}\n",
    );
    f.source("home/documents.toml", source);
    f.source("home/photos.toml", source.replace("documents_sync_", "photos_sync_"));
    f.source("home/documents-password.txt", "{{documents_sync_password}}\n");
    f.source("home/photos-password.txt", "{{photos_sync_password}}\n");
    for path in ["home/documents.toml", "home/photos.toml"] {
        assert_success(tuckin_secret_input(
            f.repo.path(),
            &["edit", path, "--seal=password"],
            &identity,
            b"same-demo-password",
        ));
    }
    let key = slash(&identity);
    let envs = [("AGE_IDENTITY_FILE", key.as_str())];
    assert_success(tuckin_age(f.repo.path(), &["apply", "--no-scripts"], &envs));
    let config = f.repo.path().join("tuckin.toml");
    let before: toml::Value = toml::from_str(&fs::read_to_string(&config).unwrap()).unwrap();
    let photo_client = fs::read(f.target.path().join("photos.toml")).unwrap();
    let photo_password = fs::read(f.target.path().join("photos-password.txt")).unwrap();
    assert_eq!(photo_client, b"password = \"same-demo-password\"\n");
    assert_eq!(photo_password, b"same-demo-password\n");

    let edited = assert_success(tuckin_secret_input(
        f.repo.path(),
        &["edit", "home/documents.toml", "--seal=password"],
        &identity,
        b"documents-next",
    ));
    assert!(String::from_utf8_lossy(&edited.stdout).contains("data.documents_sync_password"));
    assert_success(tuckin_age(
        f.repo.path(),
        &["apply", "--no-scripts", "home/documents.toml", "home/documents-password.txt"],
        &envs,
    ));
    assert_eq!(
        fs::read(f.target.path().join("documents.toml")).unwrap(),
        b"password = \"documents-next\"\n"
    );
    assert_eq!(
        fs::read(f.target.path().join("documents-password.txt")).unwrap(),
        b"documents-next\n"
    );

    f.target("documents.toml", "password = \"collected-demo-password\"\n");
    assert_success(tuckin_age(
        f.repo.path(),
        &["absorb", "home/documents.toml", "--seal=password"],
        &envs,
    ));
    assert_success(tuckin_age(
        f.repo.path(),
        &["apply", "--no-scripts", "home/documents-password.txt"],
        &envs,
    ));
    assert_eq!(
        fs::read(f.target.path().join("documents-password.txt")).unwrap(),
        b"collected-demo-password\n"
    );
    let after: toml::Value = toml::from_str(&fs::read_to_string(config).unwrap()).unwrap();
    assert_eq!(before["data"]["photos_sync_password"], after["data"]["photos_sync_password"]);
    assert_eq!(fs::read(f.target.path().join("photos.toml")).unwrap(), photo_client);
    assert_eq!(fs::read(f.target.path().join("photos-password.txt")).unwrap(), photo_password);
    assert_eq!(fs::read_to_string(f.repo.path().join("home/documents.toml")).unwrap(), source);
    assert!(assert_success(tuckin_age(f.repo.path(), &["diff"], &envs)).stdout.is_empty());
}

#[test]
fn complete_record_preserves_software_changes_and_restores_a_missing_file() {
    let f = fixture();
    f.source(
        "home/a.txt",
        concat!(
            "{{#record prefix=\"runtime=\" name=\"runtime\"}}old{{/record}}\n",
            "{{#patch prefix=\"account=\" name=\"account\"}}alice{{/patch}}",
        ),
    );
    let initial = concat!(
        "literal=\\{{not_a_template}}\r\nsources = ['{{ env(\"HOME\") }}/projects']\r\n",
        "sample={{#seal}}demo{{/seal}} {{! example }}\r\n",
        "\truntime=old\r\n\taccount=alice\r\nother=42\r\n"
    )
    .as_bytes();
    f.target("a.txt", initial);
    assert_success(tuckin(f.repo.path(), &["absorb", "--whole", "home/a.txt"]));
    let source = fs::read_to_string(f.repo.path().join("home/a.txt")).unwrap();
    assert!(source.starts_with("{{#record}}"));
    assert!(source.contains("sources = ['{{ env(\"HOME\") }}/projects']"));
    assert!(source.contains(r"sample=\{{#seal}}demo\{{/seal}} \{{! example }}"));
    assert!(source.contains("name=\"runtime\""));
    assert_success(tuckin(f.repo.path(), &["apply", "--no-scripts", "home/a.txt"]));
    let changed = String::from_utf8(initial.to_vec())
        .unwrap()
        .replace("runtime=old", "runtime=new")
        .replace("other=42", "other=43");
    f.target("a.txt", &changed);
    let out = assert_success(tuckin(f.repo.path(), &["apply", "--no-scripts", "home/a.txt"]));
    assert!(String::from_utf8(out.stdout).unwrap().contains("unchanged\t1\n"));
    assert_eq!(fs::read(f.target.path().join("a.txt")).unwrap(), changed.as_bytes());
    assert_success(tuckin(f.repo.path(), &["absorb", "home/a.txt"]));
    assert!(assert_success(tuckin(f.repo.path(), &["diff", "home/a.txt"])).stdout.is_empty());
    fs::remove_file(f.target.path().join("a.txt")).unwrap();
    assert_success(tuckin(f.repo.path(), &["apply", "--no-scripts", "home/a.txt"]));
    assert_eq!(fs::read(f.target.path().join("a.txt")).unwrap(), changed.as_bytes());
    assert!(assert_success(tuckin(f.repo.path(), &["diff", "home/a.txt"])).stdout.is_empty());
    assert_eq!(
        assert_success(tuckin(f.repo.path(), &["absorb", "home/a.txt"])).stdout,
        b"updated\t0\n"
    );
}

#[test]
fn applying_a_public_slot_does_not_bless_a_changed_shared_record() {
    let f = fixture_with("\n[data]\ntoken = \"old\"\n");
    f.source(
        "home/a.txt",
        concat!(
            "{{#record prefix=\"token=\" name=\"token\"}}{{token}}{{/record}}\n",
            "{{#patch prefix=\"x=\"}}1{{/patch}}",
        ),
    );
    f.target("a.txt", "token=old\nx=1\nlocal=keep\n");
    assert_success(tuckin(f.repo.path(), &["absorb", "--whole", "home/a.txt"]));
    f.target("a.txt", "token=new\nx=1\nlocal=keep\n");
    let source = fs::read_to_string(f.repo.path().join("home/a.txt"))
        .unwrap()
        .replace("}}1{{/patch}}", "}}2{{/patch}}");
    f.source("home/a.txt", source);
    assert_success(tuckin(f.repo.path(), &["apply", "--no-scripts", "home/a.txt"]));
    assert_eq!(fs::read(f.target.path().join("a.txt")).unwrap(), b"token=new\nx=2\nlocal=keep\n");
    assert_success(tuckin(f.repo.path(), &["absorb", "home/a.txt"]));
    let config = fs::read_to_string(f.repo.path().join("tuckin.toml")).unwrap();
    assert!(config.contains("\"new\""), "the changed observed value was not collected");
}

#[test]
fn passive_ciphertext_is_not_opened_but_redacts_a_public_patch() {
    let f = fixture();
    f.source(
        "home/a.txt",
        concat!(
            "{{#record prefix=\"runtime=\" name=\"runtime\"}}{{#seal}}AAAA{{/seal}}{{/record}}\n",
            "{{#patch prefix=\"x=\"}}2{{/patch}}",
        ),
    );
    f.target("a.txt", "runtime=private-runtime-value\nx=1\n");
    let preview = tuckin(f.repo.path(), &["diff", "--patch", "home/a.txt"]);
    assert_eq!(preview.status.code(), Some(1));
    assert!(!String::from_utf8_lossy(&preview.stdout).contains("private-runtime-value"));
    let out = assert_success(tuckin(
        f.repo.path(),
        &["apply", "--no-scripts", "--overwrite", "home/a.txt"],
    ));
    assert!(String::from_utf8(out.stdout).unwrap().contains("bytes\tredacted"));
    assert_eq!(
        fs::read(f.target.path().join("a.txt")).unwrap(),
        b"runtime=private-runtime-value\nx=2\n"
    );
}

#[test]
fn record_only_apply_performs_no_private_repair_or_decryption() {
    let f = fixture();
    f.source("home/a.txt", "{{#record prefix=\"runtime=\"}}{{#seal}}AAAA{{/seal}}{{/record}}");
    f.target("a.txt", "runtime=private-runtime-value\n");
    let out = assert_success(tuckin(f.repo.path(), &["apply", "--no-scripts", "home/a.txt"]));
    assert_eq!(out.stdout, b"created\t0\noverwritten\t0\nunchanged\t1\nbytes\t0\n");
    assert_eq!(
        fs::read(f.target.path().join("a.txt")).unwrap(),
        b"runtime=private-runtime-value\n"
    );
}

#[test]
fn complete_recording_refuses_missing_or_unfilled_private_slots_before_writes() {
    let f = fixture();
    let source = "{{#patch prefix=\"secret=\" name=\"secret\"}}{{#seal}}{{/seal}}{{/patch}}";
    f.source("home/a.txt", source);
    f.target("a.txt", "secret=must-not-enter-source\nother=42\n");
    let out = tuckin(f.repo.path(), &["absorb", "--whole", "home/a.txt"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(code_of(&out), "E-E1");
    assert_eq!(fs::read_to_string(f.repo.path().join("home/a.txt")).unwrap(), source);
    assert!(!String::from_utf8_lossy(&out.stderr).contains("must-not-enter-source"));
    fs::remove_file(f.target.path().join("a.txt")).unwrap();
    let out = tuckin(f.repo.path(), &["absorb", "--whole", "home/a.txt"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(fs::read_to_string(f.repo.path().join("home/a.txt")).unwrap(), source);
}

#[test]
fn a_whole_document_keeps_capture_slots_and_whole_file_protection() {
    let f = fixture_with("\n[data]\nuser = \"alice\"\n");
    f.source(
        "home/a.txt",
        concat!(
            "{{#patch}}\nfixed=one\n",
            "{{#patch prefix=\"user=\" name=\"user\"}}{{user}}{{/patch}}\n",
            "{{/patch}}\n",
        ),
    );
    assert_success(tuckin(f.repo.path(), &["apply", "--no-scripts", "home/a.txt"]));
    assert_eq!(fs::read(f.target.path().join("a.txt")).unwrap(), b"fixed=one\nuser=alice\n");
    f.target("a.txt", "fixed=two\nuser=alice\nadded=yes\n");
    let out = tuckin(f.repo.path(), &["apply", "--no-scripts", "home/a.txt"]);
    assert_eq!(out.status.code(), Some(2));
    assert_success(tuckin(f.repo.path(), &["absorb", "home/a.txt"]));
    let source = fs::read_to_string(f.repo.path().join("home/a.txt")).unwrap();
    assert!(source.starts_with("{{#patch}}"));
    assert!(source.contains("{{user}}"));
    assert!(source.contains("added=yes"));
    assert!(assert_success(tuckin(f.repo.path(), &["diff", "home/a.txt"])).stdout.is_empty());
}

#[test]
fn invalid_record_locations_never_fall_back_to_whole_replacement() {
    let f = fixture();
    f.source(
        "home/a.txt",
        "{{#record}}\nlocal=old\n{{#patch prefix=\"x=\"}}new{{/patch}}\n{{/record}}",
    );
    f.target("a.txt", "local=current\ny=keep\n");
    let out = tuckin(f.repo.path(), &["apply", "--no-scripts", "--overwrite", "home/a.txt"]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(code_of(&out), "E-PA1");
    assert_eq!(fs::read(f.target.path().join("a.txt")).unwrap(), b"local=current\ny=keep\n");
}

#[test]
fn complete_documents_share_seal_selection_rotation_and_target_recovery() {
    for whole in [false, true] {
        let f = fixture_with("[data]\nuser = { seal = '' }\n");
        let (_old_keys, old) = f.prepare_seals();
        let old_text = slash(&old);
        let old_env = [("AGE_IDENTITY_FILE", old_text.as_str())];
        f.source(
            "home/a.txt",
            concat!(
                "{{#record name=\"token\" prefix=\"token=\"}}{{#seal}}{{/seal}}{{/record}}\n",
                "{{#record name=\"user\" prefix=\"user=\"}}{{user}}{{/record}}\n",
                "{{#patch prefix=\"x=\"}}1{{/patch}}",
            ),
        );
        f.target(
            "a.txt",
            "{{ 'unfinished\ntoken=private-token\nuser=private-user\nx=1\nother=42\n",
        );
        for name in ["token", "user"] {
            assert_success(tuckin_age(
                f.repo.path(),
                &["absorb", "home/a.txt", &format!("--seal={name}")],
                &old_env,
            ));
        }
        assert_success(tuckin_age(f.repo.path(), &["absorb", "--whole", "home/a.txt"], &old_env));
        if whole {
            let source = fs::read_to_string(f.repo.path().join("home/a.txt")).unwrap();
            f.source(
                "home/a.txt",
                source
                    .replacen("{{#record}}", "{{#patch}}", 1)
                    .strip_suffix("{{/record}}\n")
                    .unwrap()
                    .to_owned()
                    + "{{/patch}}\n",
            );
        }
        let original = fs::read(f.repo.path().join("home/a.txt")).unwrap();
        assert!(!String::from_utf8_lossy(&original).contains("private-token"));
        assert!(!String::from_utf8_lossy(&original).contains("private-user"));
        assert_success(tuckin_age(
            f.repo.path(),
            &["apply", "--no-scripts", "home/a.txt"],
            &old_env,
        ));
        assert_success(tuckin_age(f.repo.path(), &["absorb", "home/a.txt"], &old_env));
        assert_eq!(fs::read(f.repo.path().join("home/a.txt")).unwrap(), original);
        assert_success(tuckin_secret_input(
            f.repo.path(),
            &["edit", "home/a.txt", "--seal=token"],
            &old,
            b"edited-token",
        ));
        fs::remove_file(f.target.path().join("a.txt")).unwrap();
        let (_new_keys, new) = identity_dir();
        let public = supply_identity(&new);
        set_recipients(f.repo.path(), &[&public]);
        let rotated = assert_success(tuckin_age(f.repo.path(), &["edit", "--rekey"], &old_env));
        assert!(String::from_utf8_lossy(&rotated.stdout).contains("definitions\t2"));
        let new_text = slash(&new);
        let new_env = [("AGE_IDENTITY_FILE", new_text.as_str())];
        assert_success(tuckin_age(
            f.repo.path(),
            &["apply", "--no-scripts", "home/a.txt"],
            &new_env,
        ));
        assert_eq!(
            fs::read(f.target.path().join("a.txt")).unwrap(),
            b"{{ 'unfinished\ntoken=edited-token\nuser=private-user\nx=1\nother=42\n"
        );
        f.target("a.txt", "token=recovered-token\nuser=recovered-user\nx=1\nother=43\n");
        let missing = slash(&old.with_file_name("missing-identity"));
        assert_success(tuckin_age(
            f.repo.path(),
            &["absorb", "--rekey", "home/a.txt"],
            &[("AGE_IDENTITY_FILE", &missing)],
        ));
        fs::remove_file(f.target.path().join("a.txt")).unwrap();
        assert_success(tuckin_age(
            f.repo.path(),
            &["apply", "--no-scripts", "home/a.txt"],
            &new_env,
        ));
        assert_eq!(
            fs::read(f.target.path().join("a.txt")).unwrap(),
            b"token=recovered-token\nuser=recovered-user\nx=1\nother=43\n"
        );
        assert!(
            assert_success(tuckin_age(f.repo.path(), &["diff", "home/a.txt"], &new_env))
                .stdout
                .is_empty()
        );
    }
}

#[test]
fn protected_edit_collapses_local_seals_inside_a_complete_record() {
    let f = fixture();
    let (keys, identity) = f.prepare_seals();
    let source = "{{#record}}\n{{ 'unfinished\n{{#record name=\"token\" prefix=\"token=\"}}{{#seal}}{{/seal}}{{/record}}\n{{/record}}\n";
    f.source("home/a.txt", source);
    let edited = source.replace("{{#seal}}", "{{#seal}}private-editor-value");
    let (name, body) = shell::writer(&edited);
    let editor = executable(keys.path(), name, body);
    let identity_text = slash(&identity);
    let env = [("AGE_IDENTITY_FILE", identity_text.as_str())];
    assert_success(tuckin_edited(f.repo.path(), &["edit", "home/a.txt"], &env, &editor));
    assert!(
        !fs::read_to_string(f.repo.path().join("home/a.txt"))
            .unwrap()
            .contains("private-editor-value")
    );
    assert_success(tuckin_age(f.repo.path(), &["apply", "--no-scripts", "home/a.txt"], &env));
    assert_eq!(
        fs::read(f.target.path().join("a.txt")).unwrap(),
        b"{{ 'unfinished\ntoken=private-editor-value\n"
    );
}

#[test]
fn complete_capture_cannot_implicitly_fill_whole_private_definitions() {
    let f = fixture_with("[data]\nsecret = { seal = '' }\n");
    for source in ["{{#seal}}{{/seal}}", "{{secret}}"] {
        f.source("home/a.txt", source);
        f.target("a.txt", "must-not-be-captured-implicitly");
        let before = fs::read(f.repo.path().join("tuckin.toml")).unwrap();
        let output = tuckin(f.repo.path(), &["absorb", "--whole", "home/a.txt"]);
        assert_eq!(code_of(&output), "E-E1");
        assert_eq!(fs::read_to_string(f.repo.path().join("home/a.txt")).unwrap(), source);
        assert_eq!(fs::read(f.repo.path().join("tuckin.toml")).unwrap(), before);
    }
}

#[test]
fn generated_fragments_compare_the_admitted_body_without_source_framing() {
    for role in ["patch", "record"] {
        let f = fixture();
        let source = "{{#ROLE after_line=\"START\" before_line=\"END\"}}\n{{env \"TUCKIN_RECORD_VALUE\"}}\n{{/ROLE}}\n".replace("ROLE", role);
        let target = b"START\nready\nEND\nlocal=keep\n";
        f.source("home/a.txt", &source);
        f.target("a.txt", target);
        let envs = [("TUCKIN_RECORD_VALUE", "ready")];
        assert_success(tuckin_age(f.repo.path(), &["absorb", "home/a.txt"], &envs));
        assert_eq!(fs::read_to_string(f.repo.path().join("home/a.txt")).unwrap(), source);
        assert_success(tuckin_age(f.repo.path(), &["absorb", "--whole", "home/a.txt"], &envs));
        fs::remove_file(f.target.path().join("a.txt")).unwrap();
        assert_success(tuckin_age(f.repo.path(), &["apply", "--no-scripts", "home/a.txt"], &envs));
        assert_eq!(fs::read(f.target.path().join("a.txt")).unwrap(), target);
    }
}
