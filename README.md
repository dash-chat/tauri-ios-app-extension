# tauri-ios-app-extension

Lets a Tauri plugin ship an iOS app extension (a notification service extension, a network extension, …) whose code lives in the plugin's Swift package and the app's Rust library.

From the plugin's build script, `ensure` adds an app-extension target to the app's Xcode project, unless the app already has an extension of that kind:

```rust
use tauri_ios_app_extension::{Entitlement, Extension, APP_GROUPS};

fn main() {
    let app_group = tauri_ios_app_extension::ensure(&Extension {
        target: "NotificationService",
        extension_point: "com.apple.usernotifications.service",
        principal_class: "TauriNotificationService",
        link_symbol: "tauri_plugin_notification_service",
        app_group: true,
        entitlements: &[Entitlement::Enabled("com.apple.developer.usernotifications.filtering")],
    });
    #[cfg(target_os = "macos")]
    if let Some(app_group) = app_group {
        tauri_ios_app_extension::exclusively(|| {
            tauri_plugin::mobile::update_entitlements(|entitlements| {
                let _ = tauri_ios_app_extension::add_entitlement(
                    entitlements,
                    Entitlement::Includes(APP_GROUPS, &app_group),
                );
            })
        })
        .expect("failed to update the app's entitlements");
    }
    tauri_plugin::Builder::new(COMMANDS).ios_path("ios").build();
}
```

In the plugin's Swift package, the principal class needs `@objc(Name)`, and a `@_cdecl` function named `link_symbol` next to it, which the target links by name so the linker keeps the class. The app gets no source files, only the extension's Info.plist and entitlements.

What the app itself needs, like the App Group `ensure` returns, goes in with Tauri's `tauri_plugin::mobile::update_entitlements`.

The project is read with the `plist` crate; since it cannot write Xcode's format, the target is inserted into the project's text.

The target builds the app's Rust code and links its own copy of `libapp.a`, with the system libraries the app links. The target's name is also the last part of its bundle id.

An app needs no setup, and can leave `gen/apple` out of git: the first `tauri ios build` or `tauri ios dev` adds the extension while it builds the app, and includes it in the archive it makes next. Only a first build that skips straight to the archive (`--archive-only`, `--no-sign`) misses it, so that one fails and asks to run it again. When building from Xcode, build twice the first time. In an app that already has an extension, the first build after adding another can stop with "Entitlements file was modified during the build": build again.
