//! install.sh puts everything where PREFIX says.
#![cfg(all(unix, not(target_os = "macos")))]

use std::process::Command;

#[test]
fn a_relative_prefix_counts_from_where_you_are() {
    let dir = std::env::temp_dir().join(format!("nyxr-install-{}", std::process::id()));
    let (release, here) = (dir.join("release"), dir.join("here"));
    std::fs::create_dir_all(&release).unwrap();
    std::fs::create_dir_all(&here).unwrap();
    std::fs::copy(concat!(env!("CARGO_MANIFEST_DIR"), "/install.sh"), release.join("install.sh")).unwrap();
    for f in ["nyxr", "nyxr.desktop", "nyxr.svg"] {
        std::fs::write(release.join(f), f).unwrap();
    }
    let run = |prefix: &str| {
        let out = Command::new("sh").arg("../release/install.sh").env("PREFIX", prefix).current_dir(&here).output();
        assert!(out.unwrap().status.success());
    };
    run("out");
    let whole = dir.join("whole");
    run(whole.to_str().unwrap());
    let there = [here.join("out/bin/nyxr").exists(), whole.join("bin/nyxr").exists(), release.join("out").exists()];
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(there, [true, true, false]);
}

#[test]
fn the_menu_finds_the_program_and_its_icon_by_their_whole_path() {
    let dir = std::env::temp_dir().join(format!("nyxr-menu-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for f in ["install.sh", "nyxr.desktop", "assets/nyxr.svg"] {
        let from = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(f);
        std::fs::copy(&from, dir.join(from.file_name().unwrap())).unwrap();
    }
    std::fs::write(dir.join("nyxr"), "").unwrap();
    let entry = |prefix: &str| {
        let to = dir.join(prefix);
        assert!(Command::new("sh").arg(dir.join("install.sh")).env("PREFIX", &to).status().unwrap().success());
        std::fs::read_to_string(to.join("share/applications/nyxr.desktop")).unwrap()
    };
    let (own, package) = (entry("100% mine"), entry("package/usr"));
    std::fs::remove_dir_all(&dir).unwrap();
    let at = dir.display();
    assert!(own.contains(&format!("\nExec=\"{at}/100%% mine/bin/nyxr\" %u\n")), "{own}");
    assert!(own.contains(&format!("\nIcon={at}/100% mine/share/icons/hicolor/scalable/apps/nyxr.svg\n")), "{own}");
    // Nothing else changes, and a package that is put together elsewhere keeps the names.
    let real = include_str!("../nyxr.desktop");
    assert_eq!(own.lines().count(), real.lines().count());
    assert_eq!(package, real);
}
