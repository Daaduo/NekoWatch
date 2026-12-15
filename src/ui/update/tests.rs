use super::*;
use serde_json::{Value, json};

fn release() -> Value {
    json!({
        "tag_name":"v3.10.0", "draft":false,"prerelease":false,
        "assets":(["Setup-x64.exe","Portable-x64.zip"].map(|n| json!({
            "name": format!("NekoWatch-3.10.0-{n}"),"id":42,"size":123456,
            "state":"uploaded","digest":format!("sha256:{}", "ac".repeat(32))
        })))
    })
}
fn read(value: &Value, current: &str, installed: bool) -> Outcome<Option<Package>> {
    select(&serde_json::to_vec(value).unwrap(), current, installed)
}
#[test]
fn stable_versions_compare_numerically() {
    for bad in [
        "",
        "3.4",
        "v3.4.0",
        "3.04.0",
        "3.4.0-rc1",
        "3.4.0+test",
        "1.2.3.4",
        "+3.2.0",
        "99999.2.1",
    ] {
        assert!(version(bad).is_err());
    }
    assert!(read(&release(), "3.9.9", true).unwrap().is_some());
    assert!(read(&release(), "3.10.0", false).unwrap().is_none());
    assert!(read(&release(), "4.0.0", true).unwrap().is_none());
}
#[test]
fn rejects_preview_missing_or_ambiguous_releases() {
    for key in ["draft", "prerelease"] {
        let mut r = release();
        r[key] = json!(true);
        assert!(read(&r, "3.4.0", true).is_err());
    }
    let mut r = release();
    r["assets"][1] = r["assets"][0].clone();
    assert!(read(&r, "3.4.0", true).is_err());
    assert!(read(&r, "3.4.0", false).is_err());
    assert!(select(b"not json", "3.4.0", true).is_err());
}
#[test]
fn enforces_size_hash_state_and_exact_package_type() {
    for (field, value) in [
        ("size", json!(0)),
        ("size", json!(67108865)),
        ("id", json!(0)),
        ("state", json!("new")),
        ("name", json!("../NekoWatch-3.10.0-Setup-x64.exe")),
        ("digest", Value::Null),
        ("digest", json!("sha256:abc")),
        ("digest", json!(format!("sha256:{}", "g".repeat(64)))),
    ] {
        let mut r = release();
        r["assets"][0][field] = value;
        assert!(read(&r, "3.4.0", true).is_err());
        let p = read(&r, "3.4.0", false).unwrap().unwrap();
        assert_eq!(p.hash, "ac".repeat(32));
        assert!(!p.setup);
    }
}
#[test]
fn preview_and_unpacked_builds_never_start_network() {
    let ctx = Context::default();
    for (name, preview) in [("app", true), ("release", false)] {
        let home = Paths::for_app(Path::new(name));
        let mut updater = Updater::new(&home, preview);
        updater.start(&home, &ctx, Task::Check);
        assert!(updater.worker.is_none() && !updater.private);
    }
}
#[test]
fn windows_helper_communicates_without_a_shell_profile() {
    let home = Paths::for_app(&std::env::current_dir().unwrap().join("app"));
    let out = helper(&home, "[Console]::WriteLine('READY');exit 0", None, false)
        .unwrap()
        .output()
        .unwrap();
    assert!(out.status.success());
    assert_eq!(String::from_utf8(out.stdout).unwrap().trim(), "READY");
}
