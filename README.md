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
        tauri_plugin::mobile::update_entitlements(|entitlements| {
            let _ = tauri_ios_app_extension::add_entitlement(
                entitlements,
                Entitlement::Includes(APP_GROUPS, &app_group),
            );
        })
        .expect("failed to update the app's entitlements");
    }
    tauri_plugin::Builder::new(COMMANDS).ios_path("ios").build();
}
```

In the plugin's Swift package, the principal class needs `@objc(Name)`, and a `@_cdecl` function named `link_symbol` next to it, which the target references so the linker keeps the class.

What the app itself needs, like the App Group `ensure` returns, goes in with Tauri's `tauri_plugin::mobile::update_entitlements`.

The project is read with the `plist` crate; since it cannot write Xcode's format, the target is inserted into the project's text.

The target builds the app's Rust code and links its own copy of `libapp.a`, with the system libraries the app links. It is added while xcodebuild already builds the app, so the extension is built from the next build on. The target's name is also the last part of its bundle id.
