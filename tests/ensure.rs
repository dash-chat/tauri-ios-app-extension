use std::{env, fs, path::Path};

use tauri_ios_app_extension::{Entitlement, Extension};

const APP: &str = "network-wake-example";

const SERVICE: Extension = Extension {
    target: "NotificationService",
    extension_point: "com.apple.usernotifications.service",
    principal_class: "TestNotificationService",
    link_symbol: "test_notification_service",
    app_group: true,
    entitlements: &[Entitlement::Enabled(
        "com.apple.developer.usernotifications.filtering",
    )],
    app_entitlements: &[Entitlement::Includes(
        "com.apple.developer.associated-domains",
        "applinks:example.org",
    )],
};

/// One test: `ensure` reads the build environment, which tests share.
#[test]
fn adds_the_extension_once() {
    let project = copy_fixture();
    env::set_var("TAURI_IOS_PROJECT_PATH", &project);
    env::set_var("TAURI_IOS_APP_NAME", APP);
    let pbxproj_path = project.join(format!("{APP}.xcodeproj/project.pbxproj"));
    let original = fs::read_to_string(&pbxproj_path).unwrap();

    env::set_var("TARGET", "aarch64-apple-darwin");
    tauri_ios_app_extension::ensure(&SERVICE);
    assert_eq!(fs::read_to_string(&pbxproj_path).unwrap(), original);

    env::set_var("TARGET", "aarch64-apple-ios");
    tauri_ios_app_extension::ensure(&SERVICE);
    let added = fs::read_to_string(&pbxproj_path).unwrap();
    for expected in [
        "productType = \"com.apple.product-type.app-extension\";",
        "NotificationService.appex in Embed Foundation Extensions",
        "PRODUCT_BUNDLE_IDENTIFIER = \"org.dashchat.networkwake.example.NotificationService\";",
        "\"$(DERIVED_FILE_DIR)/rust/arm64\"",
        "cp \\\"$PROJECT_DIR/Externals/$arch/$CONFIGURATION/libapp.a\\\"",
    ] {
        assert!(added.contains(expected), "{expected} missing");
    }

    let extension_dir = project.join("NotificationService");
    let info = plist::Value::from_file(extension_dir.join("Info.plist")).unwrap();
    let info = info.as_dictionary().unwrap();
    let app_info = plist::Value::from_file(project.join(format!("{APP}_iOS/Info.plist"))).unwrap();
    for key in ["CFBundleShortVersionString", "CFBundleVersion"] {
        assert_eq!(
            info.get(key),
            app_info.as_dictionary().unwrap().get(key),
            "{key}"
        );
    }
    let stub = fs::read_to_string(extension_dir.join("TestNotificationService.c")).unwrap();
    assert!(stub.contains("extern void test_notification_service(void);"));

    let group = "group.org.dashchat.networkwake.example";
    let extension = entitlements(&extension_dir.join("NotificationService.entitlements"));
    assert_eq!(
        extension.get("com.apple.developer.usernotifications.filtering"),
        Some(&true.into())
    );
    assert_eq!(
        strings(&extension, "com.apple.security.application-groups"),
        [group]
    );
    let app = entitlements(&project.join(format!("{APP}_iOS/{APP}_iOS.entitlements")));
    assert_eq!(
        strings(&app, "com.apple.security.application-groups"),
        [group]
    );
    assert_eq!(
        strings(&app, "com.apple.developer.associated-domains"),
        ["applinks:example.org"]
    );
    assert!(app
        .get("com.apple.developer.usernotifications.filtering")
        .is_none());

    tauri_ios_app_extension::ensure(&SERVICE);
    assert_eq!(fs::read_to_string(&pbxproj_path).unwrap(), added);
}

fn copy_fixture() -> std::path::PathBuf {
    let to = env::temp_dir().join(format!("tauri-ios-app-extension-{}", std::process::id()));
    let _ = fs::remove_dir_all(&to);
    copy_dir(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/app"),
        &to,
    );
    to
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

fn entitlements(path: &Path) -> plist::Dictionary {
    plist::Value::from_file(path)
        .unwrap()
        .into_dictionary()
        .unwrap()
}

fn strings<'a>(entitlements: &'a plist::Dictionary, key: &str) -> Vec<&'a str> {
    entitlements[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_string().unwrap())
        .collect()
}
