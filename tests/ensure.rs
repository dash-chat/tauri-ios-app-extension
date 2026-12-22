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
};

/// One test: `ensure` reads the build environment, which tests share.
#[test]
fn adds_the_extension_once() {
    let project = copy_fixture();
    env::set_var("TAURI_IOS_PROJECT_PATH", &project);
    env::set_var("TAURI_IOS_APP_NAME", APP);
    let pbxproj_path = project.join(format!("{APP}.xcodeproj/project.pbxproj"));
    let original = fs::read_to_string(&pbxproj_path).unwrap();

    let app_entitlements_path = project.join(format!("{APP}_iOS/{APP}_iOS.entitlements"));
    let app_entitlements = fs::read_to_string(&app_entitlements_path).unwrap();

    env::set_var("TARGET", "aarch64-apple-darwin");
    assert_eq!(tauri_ios_app_extension::ensure(&SERVICE), None);
    assert_eq!(fs::read_to_string(&pbxproj_path).unwrap(), original);

    env::set_var("TARGET", "aarch64-apple-ios");
    let group = "group.org.dashchat.networkwake.example";
    assert_eq!(
        tauri_ios_app_extension::ensure(&SERVICE).as_deref(),
        Some(group)
    );
    let added = fs::read_to_string(&pbxproj_path).unwrap();
    let reparsed: plist::Dictionary = plist::from_reader_ascii(added.as_bytes()).unwrap();
    assert_eq!(
        reparsed["objects"].as_dictionary().unwrap().len(),
        plist::from_reader_ascii::<_, plist::Dictionary>(original.as_bytes()).unwrap()["objects"]
            .as_dictionary()
            .unwrap()
            .len()
            + 12
    );
    for expected in [
        "productType = \"com.apple.product-type.app-extension\";",
        "NotificationService.appex in Embed Foundation Extensions",
        "PRODUCT_BUNDLE_IDENTIFIER = org.dashchat.networkwake.example.NotificationService;",
        "\"$(DERIVED_FILE_DIR)/rust/arm64\"",
        "\"-u\", \"_test_notification_service\"",
        "VERSIONING_SYSTEM = \"apple-generic\";",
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
    let mut files: Vec<_> = fs::read_dir(&extension_dir)
        .unwrap()
        .map(|file| file.unwrap().file_name().into_string().unwrap())
        .collect();
    files.sort();
    assert_eq!(files, ["Info.plist", "NotificationService.entitlements"]);

    let extension = entitlements(&extension_dir.join("NotificationService.entitlements"));
    assert_eq!(
        extension.get("com.apple.developer.usernotifications.filtering"),
        Some(&true.into())
    );
    assert_eq!(
        strings(&extension, tauri_ios_app_extension::APP_GROUPS),
        [group]
    );
    assert_eq!(
        fs::read_to_string(&app_entitlements_path).unwrap(),
        app_entitlements
    );

    tauri_ios_app_extension::ensure(&SERVICE);
    assert_eq!(fs::read_to_string(&pbxproj_path).unwrap(), added);

    let principal_class = |target: &str| {
        let info = plist::Value::from_file(project.join(target).join("Info.plist")).unwrap();
        let extension = info.as_dictionary().unwrap()["NSExtension"].clone();
        extension.as_dictionary().unwrap()["NSExtensionPrincipalClass"]
            .as_string()
            .unwrap()
            .to_string()
    };
    let renamed = Extension {
        principal_class: "RenamedNotificationService",
        ..SERVICE
    };
    tauri_ios_app_extension::ensure(&renamed);
    assert_eq!(
        principal_class("NotificationService"),
        "RenamedNotificationService"
    );
    // An extension the app wrote itself, which links nothing of the plugin's.
    tauri_ios_app_extension::ensure(&Extension {
        principal_class: "NotTheirs",
        link_symbol: "another_plugin",
        ..SERVICE
    });
    assert_eq!(
        principal_class("NotificationService"),
        "RenamedNotificationService"
    );

    tauri_ios_app_extension::ensure(&Extension {
        target: "Tunnel",
        extension_point: "com.apple.networkextension.packet-tunnel",
        principal_class: "TestTunnel",
        link_symbol: "test_tunnel",
        app_group: false,
        entitlements: &[],
    });
    let both = fs::read_to_string(&pbxproj_path).unwrap();
    assert_eq!(both.matches("isa = PBXCopyFilesBuildPhase;").count(), 1);
    let objects: plist::Dictionary = plist::from_reader_ascii(both.as_bytes()).unwrap();
    let embedded = objects["objects"]
        .as_dictionary()
        .unwrap()
        .values()
        .filter_map(|object| object.as_dictionary())
        .find(|object| object["isa"].as_string() == Some("PBXCopyFilesBuildPhase"))
        .unwrap();
    assert_eq!(embedded["files"].as_array().unwrap().len(), 2);
    // Both build the Rust library to one place, so never at once.
    let target = |name: &str| {
        objects["objects"]
            .as_dictionary()
            .unwrap()
            .iter()
            .filter_map(|(id, object)| Some((id, object.as_dictionary()?)))
            .find(|(_, object)| {
                object["isa"].as_string() == Some("PBXNativeTarget")
                    && object["name"].as_string() == Some(name)
            })
            .unwrap()
    };
    let (service, _) = target("NotificationService");
    let depends_on: Vec<_> = strings(target("Tunnel").1, "dependencies")
        .into_iter()
        .map(|id| {
            let dependency = objects["objects"].as_dictionary().unwrap()[id].as_dictionary();
            dependency.unwrap()["target"].as_string().unwrap()
        })
        .collect();
    assert_eq!(depends_on, [service]);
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

#[test]
fn adds_entitlements_keeping_the_rest() {
    let mut entitlements = plist::Dictionary::new();
    entitlements.insert("aps-environment".into(), "development".into());
    for _ in 0..2 {
        tauri_ios_app_extension::add_entitlement(
            &mut entitlements,
            Entitlement::Includes(tauri_ios_app_extension::APP_GROUPS, "group.a"),
        )
        .unwrap();
    }
    tauri_ios_app_extension::add_entitlement(&mut entitlements, Entitlement::Enabled("b")).unwrap();
    assert_eq!(
        strings(&entitlements, tauri_ios_app_extension::APP_GROUPS),
        ["group.a"]
    );
    assert_eq!(entitlements.get("b"), Some(&true.into()));
    assert_eq!(entitlements.len(), 3);
}
