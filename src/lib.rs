//! Lets a Tauri plugin ship an iOS app extension: a notification service
//! extension, a network extension, any extension whose code can live in the
//! plugin's Swift package and the app's Rust library.
//!
//! The plugin's build script calls [`ensure`], which adds an app-extension
//! target to the app's Xcode project unless the app already has an extension
//! of that kind. The target builds the app's Rust code like the app does and
//! links the same `libapp.a`, which holds the plugin's Swift package; its only
//! source is a C stub that keeps the extension's principal class from being
//! stripped. The build script runs while xcodebuild already builds the app, so
//! the extension is built from the next build on.

mod files;
mod pbxproj;
mod project;

use std::{env, path::Path};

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
    /// The target references it, so the linker keeps the class.
    pub link_symbol: &'a str,
    /// Puts the app and the extension in the App Group
    /// `group.<app bundle id>`, so they can share files and settings.
    pub app_group: bool,
    /// The extension's entitlements, besides the App Group.
    pub entitlements: &'a [Entitlement<'a>],
    /// What the app needs for the extension, besides the App Group.
    pub app_entitlements: &'a [Entitlement<'a>],
}

#[derive(Debug, Clone, Copy)]
pub enum Entitlement<'a> {
    /// A boolean entitlement, set to true.
    Enabled(&'a str),
    /// An array entitlement that holds this value, among any others.
    Includes(&'a str, &'a str),
}

/// From a plugin's build script: adds `extension` to the app being built for
/// iOS, if it has no extension of that point, and keeps the versions in its
/// Info.plist in step with the app's, which iOS requires. Does nothing for
/// other targets; problems are build warnings, never errors.
pub fn ensure(extension: &Extension) {
    if !env::var("TARGET").is_ok_and(|target| target.contains("apple-ios")) {
        return;
    }
    let (Some(project_dir), Ok(app_name)) = (
        env::var_os("TAURI_IOS_PROJECT_PATH"),
        env::var("TAURI_IOS_APP_NAME"),
    ) else {
        return;
    };
    let project_dir = Path::new(&project_dir);
    println!(
        "cargo:rerun-if-changed={}",
        project::pbxproj_path(project_dir, &app_name).display()
    );
    if let Err(err) = project::ensure(project_dir, &app_name, extension) {
        println!(
            "cargo:warning=Could not add the {} extension: {err}",
            extension.target
        );
    }
}
