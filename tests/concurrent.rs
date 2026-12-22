use std::{env, fs, path::Path};

use tauri_ios_app_extension::Extension;

const APP: &str = "network-wake-example";

/// Cargo runs the build scripts of plugins at once, and each may add an
/// extension to the same project.
#[test]
fn plugins_do_not_overwrite_each_others_extensions() {
    let project = env::temp_dir().join(format!("tauri-ios-app-extension-c{}", std::process::id()));
    env::set_var("TARGET", "aarch64-apple-ios");
    env::set_var("TAURI_IOS_PROJECT_PATH", &project);
    env::set_var("TAURI_IOS_APP_NAME", APP);
    let targets: Vec<String> = (0..8).map(|n| format!("Extension{n}")).collect();
    for _ in 0..10 {
        let _ = fs::remove_dir_all(&project);
        copy_dir(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/app"),
            &project,
        );
        std::thread::scope(|scope| {
            for target in &targets {
                scope.spawn(move || {
                    let point = format!("org.example.{target}.");
                    tauri_ios_app_extension::ensure(&Extension {
                        target,
                        extension_point: &point,
                        principal_class: target,
                        link_symbol: target,
                        app_group: false,
                        entitlements: &[],
                    });
                });
            }
        });
        let pbxproj =
            fs::read_to_string(project.join(format!("{APP}.xcodeproj/project.pbxproj"))).unwrap();
        for target in &targets {
            assert!(
                pbxproj.contains(&format!("productName = {target};")),
                "{target} was lost"
            );
        }
    }
    fs::remove_dir_all(&project).unwrap();
}

fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &to.join(entry.file_name()));
        } else {
            fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }
}
