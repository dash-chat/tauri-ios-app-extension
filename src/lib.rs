//! Lets a Tauri plugin ship an iOS app extension: a notification service
//! extension, a network extension, any extension whose code can live in the
//! plugin's Swift package and the app's Rust library.
//!
//! The plugin's build script calls [`ensure`], which adds an app-extension
//! target to the app's Xcode project unless the app already has an extension
//! of that kind. What the app itself needs for the extension, the plugin adds
//! with `tauri_plugin::mobile::update_entitlements`. The target builds the
//! app's Rust code like the app does and links the same `libapp.a`, which
//! holds the plugin's Swift package; it has no sources of its own.
//!
//! The build script runs while xcodebuild already builds the app, too late for
//! that build. `tauri ios build` and `tauri ios dev` then archive the app with
//! another xcodebuild, which includes the extension; when there is only the
//! archive, [`ensure`] fails it.

mod files;
mod pbxproj;
mod project;

use std::{
    env,
    fs::File,
    hash::{DefaultHasher, Hash, Hasher},
    path::Path,
};

/// An app extension a plugin ships.
#[derive(Debug, Clone, Copy)]
pub struct Extension<'a> {
    /// The Xcode target's name, which also names the `.appex` and the folder
    /// of its files next to the app's.
    pub target: &'a str,
    /// `NSExtensionPointIdentifier`, such as
    /// `com.apple.usernotifications.service`. An app that already has an
    /// extension of this point does not get another.
    pub extension_point: &'a str,
    /// `NSExtensionPrincipalClass`: a Swift class in the plugin's package,
    /// which iOS looks up by name. Give it `@objc(Name)` so the name has no
    /// module prefix.
    pub principal_class: &'a str,
    /// A `@_cdecl` function the plugin exports next to the principal class.
    /// The target links it by name, so the linker keeps the class.
    pub link_symbol: &'a str,
    /// Puts the extension in the App Group `group.<app bundle id>`, which
    /// [`ensure`] returns for the plugin to put the app in too, so they can
    /// share files and settings.
    pub app_group: bool,
    /// The extension's entitlements, besides the App Group.
    pub entitlements: &'a [Entitlement<'a>],
}

#[derive(Debug, Clone, Copy)]
pub enum Entitlement<'a> {
    /// A boolean entitlement, set to true.
    Enabled(&'a str),
    /// An array entitlement that holds this value, among any others.
    Includes(&'a str, &'a str),
}

/// From a plugin's build script: adds `extension` to the app being built for
/// iOS, if it has no extension of that point, and keeps its Info.plist in step
/// with the app's versions, which iOS requires, and with `principal_class`.
/// Returns the App Group, when the extension is in one. Does nothing for other
/// targets. Problems are build warnings, except adding the extension during an archive,
/// which would leave it out: that fails the build, and the next one has it.
pub fn ensure(extension: &Extension) -> Option<String> {
    if !env::var("TARGET").is_ok_and(|target| target.contains("apple-ios")) {
        return None;
    }
    let (Some(project_dir), Ok(app_name)) = (
        env::var_os("TAURI_IOS_PROJECT_PATH"),
        env::var("TAURI_IOS_APP_NAME"),
    ) else {
        return None;
    };
    let project_dir = Path::new(&project_dir);
    println!(
        "cargo:rerun-if-changed={}",
        project::pbxproj_path(project_dir, &app_name).display()
    );
    match exclusively(|| project::ensure(project_dir, &app_name, extension)) {
        Ok(bundle_id) => extension.app_group.then(|| app_group(&bundle_id)),
        Err(err) => {
            println!(
                "cargo:warning=Could not add the {} extension: {err}",
                extension.target
            );
            None
        }
    }
}

/// Runs `edit` while no other build script edits the app's Xcode project.
/// Cargo runs them at once, and each would write back what it read, without the
/// other's changes. [`ensure`] does this itself; wrap
/// `tauri_plugin::mobile::update_entitlements` in it.
pub fn exclusively<T>(edit: impl FnOnce() -> T) -> T {
    let mut hasher = DefaultHasher::new();
    env::var_os("TAURI_IOS_PROJECT_PATH").hash(&mut hasher);
    let path = env::temp_dir().join(format!(
        "tauri-ios-app-extension-{:x}.lock",
        hasher.finish()
    ));
    // Unlocked when dropped. Without a lock, better to edit than not to.
    let _lock = File::create(path).and_then(|file| file.lock().map(|()| file));
    edit()
}

/// Adds `entitlement` to `entitlements`, keeping the rest: for what the app
/// needs, from `tauri_plugin::mobile::update_entitlements`.
pub fn add_entitlement(
    entitlements: &mut plist::Dictionary,
    entitlement: Entitlement,
) -> Result<(), String> {
    files::add_entitlement(entitlements, entitlement)
}

/// The key of the App Groups entitlement.
pub const APP_GROUPS: &str = "com.apple.security.application-groups";

fn app_group(bundle_id: &str) -> String {
    format!("group.{bundle_id}")
}
