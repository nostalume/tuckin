use super::*;

#[test]
fn line_and_range_selection_share_apply_diff_and_absorb() {
    let f = fixture();
    for ending in ["\n", "\r\n"] {
        f.source("home/a.txt", format!(concat!(
            "{{{{#patch \"line\" prefix=\"tabs=\" before_line=\"[python]\"}}}}true{{{{/patch}}}}\n",
            "{{{{#patch \"line\" prefix=\"tabs=\" after_line=\"[python]\" before_line=\"[group]\"}}}}false{{{{/patch}}}}\n",
            "{{{{#patch \"range\" name=\"group\" after_line=\"[group]\" before_line=\"[end]\"}}}}{0}managed=true{0}{{{{/patch}}}}",
        ), ending));
        f.target("a.txt", format!("tabs=old{ending}[python]{ending}\ttabs=old{ending}[group]{ending}old=true{ending}[end]{ending}local=42{ending}"));
        let out = assert_success(tuckin(
            f.repo.path(),
            &["apply", "--no-scripts", "--overwrite", "--list", "home/a.txt"],
        ));
        assert_eq!(out.stdout, b"overwrite\thome/a.txt\n");
        let expected = format!(
            "tabs=true{ending}[python]{ending}\ttabs=false{ending}[group]{ending}managed=true{ending}[end]{ending}local=42{ending}"
        );
        assert_eq!(fs::read(f.target.path().join("a.txt")).unwrap(), expected.as_bytes());
        let again = assert_success(tuckin(f.repo.path(), &["apply", "--no-scripts", "home/a.txt"]));
        assert!(String::from_utf8(again.stdout).unwrap().contains("unchanged\t1\n"));
        let diff = assert_success(tuckin(f.repo.path(), &["diff", "home/a.txt"]));
        assert!(diff.stdout.is_empty());
        f.target("a.txt", expected.replace("managed=true", "managed=false"));
        assert_success(tuckin(f.repo.path(), &["absorb", "home/a.txt"]));
        assert!(assert_success(tuckin(f.repo.path(), &["diff", "home/a.txt"])).stdout.is_empty());
        let target = fs::read(f.target.path().join("a.txt")).unwrap();
        let mut ambiguous = target.clone();
        ambiguous.extend_from_slice(format!("[group]{ending}").as_bytes());
        f.target("a.txt", &ambiguous);
        let failed = tuckin(f.repo.path(), &["apply", "--no-scripts", "--overwrite", "home/a.txt"]);
        assert_eq!(failed.status.code(), Some(2));
        assert_eq!(code_of(&failed), "E-PA1");
        assert_eq!(fs::read(f.target.path().join("a.txt")).unwrap(), ambiguous);
    }
}

#[test]
fn new_boundary_units_need_their_own_baseline_but_renaming_does_not() {
    let f = fixture();
    f.source(
        "home/a.txt",
        r#"{{#patch "line" prefix="x=" after="START\n" before="END"}}1{{/patch}}"#,
    );
    f.target("a.txt", "START\nx=0\nEND\n");
    assert_success(tuckin(f.repo.path(), &["apply", "--no-scripts", "--overwrite", "home/a.txt"]));
    f.source("home/a.txt", r#"{{#patch "line" name="one" prefix="x=" after_line="START" before_line="END"}}2{{/patch}}"#);
    let blocked = tuckin(f.repo.path(), &["apply", "--no-scripts", "home/a.txt"]);
    assert_eq!(blocked.status.code(), Some(2));
    assert_eq!(fs::read(f.target.path().join("a.txt")).unwrap(), b"START\nx=1\nEND\n");
    assert_success(tuckin(f.repo.path(), &["apply", "--no-scripts", "--overwrite", "home/a.txt"]));
    f.source("home/a.txt", r#"{{#patch 'line' name='two' prefix='x=' after_line='START' before_line='END' insert_before='unused='}}3{{/patch}}"#);
    assert_success(tuckin(f.repo.path(), &["apply", "--no-scripts", "home/a.txt"]));
    assert_eq!(fs::read(f.target.path().join("a.txt")).unwrap(), b"START\nx=3\nEND\n");
}

#[test]
fn named_range_seals_keep_unused_bodies_closed_and_reject_unrepresentable_input() {
    let f = fixture();
    let (_keys, identity) = f.prepare_seals();
    let identity_text = slash(&identity);
    let envs = [("AGE_IDENTITY_FILE", identity_text.as_str())];
    let declaration = concat!(
        "{{#patch \"range\" name=\"group\" after_line=\"START\" before_line=\"END\"}}{{#seal}}{{/seal}}{{/patch}}\n",
        "{{#patch \"line\" name=\"auth\" prefix=\"token=\"}}{{#seal}}{{/seal}}{{/patch}}",
    );
    f.source("home/a.txt", declaration);
    f.target("a.txt", "START\nprivate-range\nEND\ntoken=old\n");
    let invalid = tuckin_secret_input(
        f.repo.path(),
        &["edit", "home/a.txt", "--seal=group"],
        &identity,
        b"no-newline",
    );
    assert_eq!(code_of(&invalid), "E-R1");
    assert_eq!(fs::read_to_string(f.repo.path().join("home/a.txt")).unwrap(), declaration);
    assert_success(tuckin_age(f.repo.path(), &["absorb", "home/a.txt", "--seal=group"], &envs));
    let blocked = tuckin_age(f.repo.path(), &["apply", "--no-scripts", "home/a.txt"], &envs);
    assert_eq!(code_of(&blocked), "E-E1");
    assert!(String::from_utf8_lossy(&blocked.stderr).contains("--seal=auth"));
    assert_success(tuckin_secret_input(
        f.repo.path(),
        &["edit", "home/a.txt", "--seal=auth"],
        &identity,
        b"demo-token",
    ));
    assert_success(tuckin_age(
        f.repo.path(),
        &["apply", "--no-scripts", "--overwrite", "home/a.txt"],
        &envs,
    ));
    assert_eq!(
        fs::read(f.target.path().join("a.txt")).unwrap(),
        b"START\nprivate-range\nEND\ntoken=demo-token\n"
    );
    assert_success(tuckin_secret_input(
        f.repo.path(),
        &["edit", "home/a.txt", "--seal=auth"],
        &identity,
        b"changed-token",
    ));
    let preview = tuckin_age(f.repo.path(), &["diff", "--patch", "home/a.txt"], &envs);
    assert_eq!(preview.status.code(), Some(1));
    let preview = String::from_utf8(preview.stdout).unwrap();
    assert!(preview.contains("sealed content omitted"));
    assert!(!preview.contains("private-range") && !preview.contains("changed-token"));
    assert_success(tuckin_age(f.repo.path(), &["apply", "--no-scripts", "home/a.txt"], &envs));
    let source = fs::read(f.repo.path().join("home/a.txt")).unwrap();
    assert_success(tuckin_age(f.repo.path(), &["absorb", "home/a.txt"], &envs));
    assert_eq!(fs::read(f.repo.path().join("home/a.txt")).unwrap(), source);
}

#[cfg(unix)]
#[test]
fn protected_edit_rejects_a_line_body_with_a_newline_before_source_publication() {
    let f = fixture();
    let (keys, identity) = f.prepare_seals();
    let identity_text = slash(&identity);
    let envs = [("AGE_IDENTITY_FILE", identity_text.as_str())];
    let declaration =
        "{{#patch \"line\" name=\"auth\" prefix=\"token=\"}}{{#seal}}{{/seal}}{{/patch}}";
    f.source("home/a.txt", declaration);
    let edited = declaration.replace("{{#seal}}", "{{#seal}}one\ntwo");
    let (name, body) = shell::writer(&edited);
    let editor = executable(keys.path(), name, body);
    let out = tuckin_edited(f.repo.path(), &["edit", "home/a.txt"], &envs, &editor);
    assert_eq!(code_of(&out), "E-R1");
    assert_eq!(fs::read_to_string(f.repo.path().join("home/a.txt")).unwrap(), declaration);
}
