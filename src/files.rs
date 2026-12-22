//! The extension's own files.

use std::{fs, path::Path};

use crate::{Entitlement, Extension, APP_GROUPS};

const PRINCIPAL_CLASS: &str = "NSExtensionPrincipalClass";

pub(crate) fn write_extension_files(
    project_dir: &Path,
    app_bundle_id: &str,
    ext: &Extension,
) -> Result<(), String> {
    let dir = project_dir.join(ext.target);
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let (target, extension_point, principal_class) =
        (ext.target, ext.extension_point, ext.principal_class);
    let info_plist = dir.join("Info.plist");
    if !info_plist.exists() {
        let contents = plist_xml(&format!(
                "\t<key>CFBundleDisplayName</key>\n\t<string>{target}</string>\n\t<key>CFBundleExecutable</key>\n\t<string>$(EXECUTABLE_NAME)</string>\n\t<key>CFBundleIdentifier</key>\n\t<string>$(PRODUCT_BUNDLE_IDENTIFIER)</string>\n\t<key>CFBundleInfoDictionaryVersion</key>\n\t<string>6.0</string>\n\t<key>CFBundleName</key>\n\t<string>$(PRODUCT_NAME)</string>\n\t<key>CFBundlePackageType</key>\n\t<string>$(PRODUCT_BUNDLE_PACKAGE_TYPE)</string>\n\t<key>NSExtension</key>\n\t<dict>\n\t\t<key>NSExtensionPointIdentifier</key>\n\t\t<string>{extension_point}</string>\n\t\t<key>NSExtensionPrincipalClass</key>\n\t\t<string>{principal_class}</string>\n\t</dict>\n"
            ));
        fs::write(&info_plist, contents).map_err(|e| e.to_string())?;
    }
    let app_group = crate::app_group(app_bundle_id);
    let mut entitlements = ext.entitlements.to_vec();
    if ext.app_group {
        entitlements.push(Entitlement::Includes(APP_GROUPS, &app_group));
    }
    add_entitlements(&dir.join(format!("{target}.entitlements")), &entitlements)
}

/// Adds the entitlements to the file's, keeping the rest.
fn add_entitlements(path: &Path, entitlements: &[Entitlement]) -> Result<(), String> {
    let mut file = plist::Value::from_file(path)
        .unwrap_or_else(|_| plist::Value::Dictionary(plist::Dictionary::new()));
    let dict = file
        .as_dictionary_mut()
        .ok_or_else(|| format!("{} is not a dictionary", path.display()))?;
    for entitlement in entitlements {
        add_entitlement(dict, *entitlement)?;
    }
    fs::write(path, to_xml(&file)?).map_err(|e| e.to_string())
}

pub(crate) fn add_entitlement(
    entitlements: &mut plist::Dictionary,
    entitlement: Entitlement,
) -> Result<(), String> {
    match entitlement {
        Entitlement::Enabled(key) => {
            entitlements.insert(key.to_string(), true.into());
        }
        Entitlement::Includes(key, value) => {
            if !entitlements.contains_key(key) {
                entitlements.insert(key.to_string(), plist::Value::Array(vec![]));
            }
            let Some(values) = entitlements
                .get_mut(key)
                .and_then(plist::Value::as_array_mut)
            else {
                return Err(format!("{key} is not an array"));
            };
            if !values.iter().any(|v| v.as_string() == Some(value)) {
                values.push(value.to_string().into());
            }
        }
    }
    Ok(())
}

/// Keeps in step what can change after the extension was added. iOS refuses an
/// extension whose versions differ from its app's, and Tauri only writes them
/// into the app's Info.plist. `ours` is whether the extension is the plugin's:
/// its principal class is then too, and iOS crashes one it cannot find.
pub(crate) fn sync_info_plist(
    project_dir: &Path,
    app_name: &str,
    ext: &Extension,
    ours: bool,
) -> Result<(), String> {
    let app_info_plist = project_dir
        .join(format!("{app_name}_iOS"))
        .join("Info.plist");
    println!("cargo:rerun-if-changed={}", app_info_plist.display());
    let extension_info_plist = project_dir.join(ext.target).join("Info.plist");
    let (Ok(app), Ok(mut extension)) = (
        plist::Value::from_file(&app_info_plist),
        plist::Value::from_file(&extension_info_plist),
    ) else {
        return Ok(());
    };
    let (Some(app), Some(extension_dict)) = (app.as_dictionary(), extension.as_dictionary_mut())
    else {
        return Ok(());
    };
    let mut changed = false;
    for key in ["CFBundleShortVersionString", "CFBundleVersion"] {
        if let Some(version) = app.get(key) {
            if extension_dict.get(key) != Some(version) {
                extension_dict.insert(key.to_string(), version.clone());
                changed = true;
            }
        }
    }
    if let Some(point) = extension_dict
        .get_mut("NSExtension")
        .and_then(plist::Value::as_dictionary_mut)
        .filter(|_| ours)
    {
        let class = plist::Value::from(ext.principal_class);
        if point.get(PRINCIPAL_CLASS) != Some(&class) {
            point.insert(PRINCIPAL_CLASS.to_string(), class);
            changed = true;
        }
    }
    if changed {
        extension
            .to_file_xml(&extension_info_plist)
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn to_xml(value: &plist::Value) -> Result<String, String> {
    let mut xml = Vec::new();
    value.to_writer_xml(&mut xml).map_err(|e| e.to_string())?;
    String::from_utf8(xml).map_err(|e| e.to_string())
}

fn plist_xml(dict: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\">\n<dict>\n{dict}</dict>\n</plist>\n"
    )
}
