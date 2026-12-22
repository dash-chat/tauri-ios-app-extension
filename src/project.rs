//! The Xcode project: finding the app's target and adding the extension's.

use std::{
    env, fs,
    path::{Path, PathBuf},
};

use plist::{Dictionary, Value};

use crate::{
    files,
    pbxproj::{append_to_list, insert_object, object_id, quote, value},
    Extension,
};

pub(crate) fn pbxproj_path(project_dir: &Path, app_name: &str) -> PathBuf {
    project_dir
        .join(format!("{app_name}.xcodeproj"))
        .join("project.pbxproj")
}

/// Adds the extension unless the project has one of its kind, and returns the
/// app's bundle id.
pub(crate) fn ensure(
    project_dir: &Path,
    app_name: &str,
    ext: &Extension,
) -> Result<String, String> {
    let pbxproj_path = pbxproj_path(project_dir, app_name);
    let text = fs::read_to_string(&pbxproj_path).map_err(|e| e.to_string())?;
    let project = Project::parse(&text)?;
    let app = AppTarget::find(&project).ok_or("no application target in project.pbxproj")?;
    if !has_extension(&project, project_dir, ext) {
        files::write_extension_files(project_dir, &app.bundle_id, ext)?;
        fs::write(&pbxproj_path, add_target(text, &project, &app, ext))
            .map_err(|e| e.to_string())?;
        println!("{}", added_instruction(ext.target, env::var("ACTION").ok()));
    }
    files::sync_info_plist(project_dir, app_name, ext, links_ours(&project, ext))?;
    Ok(app.bundle_id)
}

/// What to tell Cargo once the target is added. The xcodebuild running now has
/// already read the project, and leaves the extension out. Tauri runs another
/// after a build, which picks it up, but none after an archive (Xcode's
/// `ACTION` is then `install`): that one is what ships.
fn added_instruction(target: &str, action: Option<String>) -> String {
    if action.as_deref() == Some("install") {
        format!(
            "cargo::error=Added the {target} extension to the Xcode project, too late for this archive to include it: run the build again"
        )
    } else {
        format!(
            "cargo:warning=Added the {target} extension to the Xcode project. When building from Xcode, build again to include it"
        )
    }
}

/// project.pbxproj as read by `plist`, which cannot write it back in its own
/// format: changes are made to the text.
struct Project {
    objects: Dictionary,
    root: String,
}

impl Project {
    fn parse(text: &str) -> Result<Self, String> {
        let mut root: Dictionary =
            plist::from_reader_ascii(text.as_bytes()).map_err(|e| e.to_string())?;
        let root_object = string(&root, "rootObject")
            .ok_or("no rootObject in project.pbxproj")?
            .to_string();
        let objects = root
            .remove("objects")
            .and_then(Value::into_dictionary)
            .ok_or("no objects in project.pbxproj")?;
        Ok(Self {
            objects,
            root: root_object,
        })
    }

    fn object(&self, id: &str) -> Option<&Dictionary> {
        self.objects.get(id)?.as_dictionary()
    }

    fn of_isa<'a>(&'a self, isa: &'a str) -> impl Iterator<Item = (&'a String, &'a Dictionary)> {
        self.objects.iter().filter_map(move |(id, object)| {
            let object = object.as_dictionary()?;
            (string(object, "isa") == Some(isa)).then_some((id, object))
        })
    }

    fn build_settings<'a>(&'a self, target: &Dictionary) -> Vec<&'a Dictionary> {
        let Some(list) = string(target, "buildConfigurationList").and_then(|id| self.object(id))
        else {
            return vec![];
        };
        strings(list, "buildConfigurations")
            .filter_map(|id| self.object(id)?.get("buildSettings")?.as_dictionary())
            .collect()
    }
}

fn string<'a>(object: &'a Dictionary, key: &str) -> Option<&'a str> {
    object.get(key)?.as_string()
}

fn strings<'a>(object: &'a Dictionary, key: &str) -> impl Iterator<Item = &'a str> {
    object
        .get(key)
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_string)
}

/// Whether some target already is such an extension, ours or one the app
/// wrote itself.
fn has_extension(project: &Project, project_dir: &Path, ext: &Extension) -> bool {
    project
        .of_isa("XCBuildConfiguration")
        .filter_map(|(_, config)| {
            string(
                config.get("buildSettings")?.as_dictionary()?,
                "INFOPLIST_FILE",
            )
        })
        .any(|info_plist| {
            fs::read_to_string(project_dir.join(info_plist))
                .is_ok_and(|plist| plist.contains(ext.extension_point))
        })
}

/// Whether some target links the plugin's extension, rather than the app
/// having written its own.
fn links_ours(project: &Project, ext: &Extension) -> bool {
    let link_symbol = format!("_{}", ext.link_symbol);
    project
        .of_isa("XCBuildConfiguration")
        .filter_map(|(_, config)| config.get("buildSettings")?.as_dictionary())
        .any(|settings| strings(settings, "OTHER_LDFLAGS").any(|flag| flag == link_symbol))
}

/// The extensions that build the app's Rust code themselves. Two at once
/// corrupt each other's library: both have Tauri write it to one place, and
/// copy it from there.
fn extensions_building_rust(project: &Project) -> Vec<(&str, &str)> {
    project
        .of_isa("PBXNativeTarget")
        .filter(|(_, target)| {
            string(target, "productType") == Some("com.apple.product-type.app-extension")
                && rust_build_script(project, target).is_some()
        })
        .filter_map(|(id, target)| Some((id.as_str(), string(target, "name")?)))
        .collect()
}

fn rust_build_script<'a>(project: &'a Project, target: &'a Dictionary) -> Option<&'a str> {
    strings(target, "buildPhases")
        .filter_map(|phase| string(project.object(phase)?, "shellScript"))
        .find(|script| script.contains("tauri ios xcode-script"))
}

/// The app target's phase that embeds extensions, when it has one.
fn embed_phase<'a>(project: &'a Project, app_target: &str) -> Option<&'a str> {
    const PLUGINS_FOLDER: &str = "13";
    strings(project.object(app_target)?, "buildPhases").find(|phase| {
        project.object(phase).is_some_and(|phase| {
            string(phase, "isa") == Some("PBXCopyFilesBuildPhase")
                && phase.get("dstSubfolderSpec").is_some_and(|folder| {
                    folder.as_string() == Some(PLUGINS_FOLDER)
                        || folder.as_signed_integer().map(|n| n.to_string()).as_deref()
                            == Some(PLUGINS_FOLDER)
                })
        })
    })
}

struct AppTarget {
    id: String,
    bundle_id: String,
    team: Option<String>,
    deployment_target: Option<String>,
    /// libapp.a is only built for the app's architectures.
    arch_settings: Vec<(String, Value)>,
    rust_build_script: Option<String>,
    /// What libapp.a needs from the system, which the app links it with.
    system_libraries: Vec<String>,
}

impl AppTarget {
    fn find(project: &Project) -> Option<Self> {
        let (id, target) = project.of_isa("PBXNativeTarget").find(|(_, target)| {
            string(target, "productType") == Some("com.apple.product-type.application")
        })?;
        let configs = project.build_settings(target);
        let setting = |key| configs.iter().find_map(|settings| string(settings, key));
        Some(Self {
            id: id.clone(),
            bundle_id: setting("PRODUCT_BUNDLE_IDENTIFIER")?.to_string(),
            team: setting("DEVELOPMENT_TEAM").map(str::to_string),
            deployment_target: setting("IPHONEOS_DEPLOYMENT_TARGET").map(str::to_string),
            arch_settings: configs
                .first()
                .map(|c| arch_settings(c))
                .unwrap_or_default(),
            rust_build_script: rust_build_script(project, target).map(str::to_string),
            system_libraries: configs
                .iter()
                .find_map(|settings| settings.get("OTHER_LDFLAGS"))
                .map(system_libraries)
                .unwrap_or_default(),
        })
    }
}

fn add_target(mut pbxproj: String, project: &Project, app: &AppTarget, ext: &Extension) -> String {
    let name = ext.target;
    let id = |part: &str| object_id(&app.bundle_id, &format!("{name}-{part}"));
    let (target, product, embed_file) = (id("target"), id("product"), id("embed-file"));
    let config_list = id("config-list");
    let (rust_phase, sources_phase, frameworks_phase) = (
        id("rust-phase"),
        id("sources-phase"),
        id("frameworks-phase"),
    );
    let root_object = &project.root;

    let configs: Vec<(String, &str)> = ["debug", "release"]
        .into_iter()
        .map(|config| (id(&format!("config-{config}")), config))
        .collect();
    for (config, config_name) in &configs {
        insert_object(
            &mut pbxproj,
            "XCBuildConfiguration",
            &format!(
                "\t\t{config} /* {config_name} */ = {{\n\t\t\tisa = XCBuildConfiguration;\n\t\t\tbuildSettings = {{\n{}\t\t\t}};\n\t\t\tname = {config_name};\n\t\t}};\n",
                build_settings(app, ext)
            ),
        );
    }
    insert_object(
        &mut pbxproj,
        "XCConfigurationList",
        &format!(
            "\t\t{config_list} /* Build configuration list for PBXNativeTarget \"{name}\" */ = {{\n\t\t\tisa = XCConfigurationList;\n\t\t\tbuildConfigurations = (\n{}\t\t\t);\n\t\t\tdefaultConfigurationIsVisible = 0;\n\t\t\tdefaultConfigurationName = release;\n\t\t}};\n",
            configs
                .iter()
                .map(|(config, config_name)| format!("\t\t\t\t{config} /* {config_name} */,\n"))
                .collect::<String>()
        ),
    );
    insert_object(
        &mut pbxproj,
        "PBXFileReference",
        &format!(
            "\t\t{product} /* {name}.appex */ = {{isa = PBXFileReference; explicitFileType = \"wrapper.app-extension\"; includeInIndex = 0; path = {name}.appex; sourceTree = BUILT_PRODUCTS_DIR; }};\n"
        ),
    );
    insert_object(
        &mut pbxproj,
        "PBXBuildFile",
        &format!(
            "\t\t{embed_file} /* {name}.appex in Embed Foundation Extensions */ = {{isa = PBXBuildFile; fileRef = {product} /* {name}.appex */; settings = {{ATTRIBUTES = (RemoveHeadersOnCopy, ); }}; }};\n"
        ),
    );
    insert_object(
        &mut pbxproj,
        "PBXSourcesBuildPhase",
        &format!(
            "\t\t{sources_phase} /* Sources */ = {{\n\t\t\tisa = PBXSourcesBuildPhase;\n\t\t\tbuildActionMask = 2147483647;\n\t\t\tfiles = (\n\t\t\t);\n\t\t\trunOnlyForDeploymentPostprocessing = 0;\n\t\t}};\n"
        ),
    );
    insert_object(
        &mut pbxproj,
        "PBXFrameworksBuildPhase",
        &format!(
            "\t\t{frameworks_phase} /* Frameworks */ = {{\n\t\t\tisa = PBXFrameworksBuildPhase;\n\t\t\tbuildActionMask = 2147483647;\n\t\t\tfiles = (\n\t\t\t);\n\t\t\trunOnlyForDeploymentPostprocessing = 0;\n\t\t}};\n"
        ),
    );
    let app_dependency = add_dependency(
        &mut pbxproj,
        root_object,
        &app.bundle_id,
        name,
        &target,
        name,
    );
    let rust_dependencies: String = extensions_building_rust(project)
        .into_iter()
        .map(|(other, other_name)| {
            let dependency = add_dependency(
                &mut pbxproj,
                root_object,
                &app.bundle_id,
                name,
                other,
                other_name,
            );
            format!("\t\t\t\t{dependency},\n")
        })
        .collect();
    // The extension links libapp.a and builds before the app embeds it, so it
    // builds the Rust code itself. No output paths: the app's phase owns them.
    // It links a copy of its own: Xcode sees the extension's link read the app
    // phase's output, and calls it a dependency cycle from the third build.
    let mut phases = format!(
        "\t\t\t\t{sources_phase} /* Sources */,\n\t\t\t\t{frameworks_phase} /* Frameworks */,\n"
    );
    if let Some(script) = &app.rust_build_script {
        insert_object(
            &mut pbxproj,
            "PBXShellScriptBuildPhase",
            &format!(
                "\t\t{rust_phase} /* Build Rust Code */ = {{\n\t\t\tisa = PBXShellScriptBuildPhase;\n\t\t\talwaysOutOfDate = 1;\n\t\t\tbuildActionMask = 2147483647;\n\t\t\tfiles = (\n\t\t\t);\n\t\t\tinputPaths = (\n\t\t\t);\n\t\t\tname = \"Build Rust Code\";\n\t\t\toutputPaths = (\n\t\t\t);\n\t\t\trunOnlyForDeploymentPostprocessing = 0;\n\t\t\tshellPath = /bin/sh;\n\t\t\tshellScript = {};\n\t\t}};\n",
                with_library_copy(script)
            ),
        );
        phases = format!("\t\t\t\t{rust_phase} /* Build Rust Code */,\n{phases}");
    }
    insert_object(
        &mut pbxproj,
        "PBXNativeTarget",
        &format!(
            "\t\t{target} /* {name} */ = {{\n\t\t\tisa = PBXNativeTarget;\n\t\t\tbuildConfigurationList = {config_list} /* Build configuration list for PBXNativeTarget \"{name}\" */;\n\t\t\tbuildPhases = (\n{phases}\t\t\t);\n\t\t\tbuildRules = (\n\t\t\t);\n\t\t\tdependencies = (\n{rust_dependencies}\t\t\t);\n\t\t\tname = {name};\n\t\t\tproductName = {name};\n\t\t\tproductReference = {product} /* {name}.appex */;\n\t\t\tproductType = \"com.apple.product-type.app-extension\";\n\t\t}};\n"
        ),
    );

    let embedded = format!("{embed_file} /* {name}.appex in Embed Foundation Extensions */");
    if let Some(embed_phase) = embed_phase(project, &app.id) {
        append_to_list(&mut pbxproj, embed_phase, "files", &embedded);
    } else {
        let embed_phase = id("embed-phase");
        insert_object(
            &mut pbxproj,
            "PBXCopyFilesBuildPhase",
            &format!(
                "\t\t{embed_phase} /* Embed Foundation Extensions */ = {{\n\t\t\tisa = PBXCopyFilesBuildPhase;\n\t\t\tbuildActionMask = 2147483647;\n\t\t\tdstPath = \"\";\n\t\t\tdstSubfolderSpec = 13;\n\t\t\tfiles = (\n\t\t\t\t{embedded},\n\t\t\t);\n\t\t\tname = \"Embed Foundation Extensions\";\n\t\t\trunOnlyForDeploymentPostprocessing = 0;\n\t\t}};\n"
            ),
        );
        append_to_list(
            &mut pbxproj,
            &app.id,
            "buildPhases",
            &format!("{embed_phase} /* Embed Foundation Extensions */"),
        );
    }
    append_to_list(&mut pbxproj, &app.id, "dependencies", &app_dependency);
    append_to_list(
        &mut pbxproj,
        root_object,
        "targets",
        &format!("{target} /* {name} */"),
    );
    if let Some((products, _)) = project
        .of_isa("PBXGroup")
        .find(|(_, group)| string(group, "name") == Some("Products"))
    {
        append_to_list(
            &mut pbxproj,
            products,
            "children",
            &format!("{product} /* {name}.appex */"),
        );
    }
    pbxproj
}

/// Adds what makes a target depend on `target`, and returns the entry for its
/// `dependencies`.
fn add_dependency(
    pbxproj: &mut String,
    root_object: &str,
    app_bundle_id: &str,
    extension: &str,
    target: &str,
    target_name: &str,
) -> String {
    // The app's dependency on the extension keeps the ids it always had.
    let suffix = if target_name == extension {
        String::new()
    } else {
        format!("-{target_name}")
    };
    let id = |part: &str| object_id(app_bundle_id, &format!("{extension}-{part}{suffix}"));
    let (proxy, dependency) = (id("proxy"), id("dependency"));
    insert_object(
        pbxproj,
        "PBXContainerItemProxy",
        &format!(
            "\t\t{proxy} /* PBXContainerItemProxy */ = {{\n\t\t\tisa = PBXContainerItemProxy;\n\t\t\tcontainerPortal = {root_object} /* Project object */;\n\t\t\tproxyType = 1;\n\t\t\tremoteGlobalIDString = {target};\n\t\t\tremoteInfo = {};\n\t\t}};\n",
            quote(target_name)
        ),
    );
    insert_object(
        pbxproj,
        "PBXTargetDependency",
        &format!(
            "\t\t{dependency} /* PBXTargetDependency */ = {{\n\t\t\tisa = PBXTargetDependency;\n\t\t\ttarget = {target} /* {target_name} */;\n\t\t\ttargetProxy = {proxy} /* PBXContainerItemProxy */;\n\t\t}};\n"
        ),
    );
    format!("{dependency} /* PBXTargetDependency */")
}

fn build_settings(app: &AppTarget, ext: &Extension) -> String {
    let name = ext.target;
    let bundle_id = format!("{}.{name}", app.bundle_id);
    let mut settings = vec![
        ("APPLICATION_EXTENSION_API_ONLY", "YES".to_string()),
        ("CODE_SIGN_ENTITLEMENTS", format!("{name}/{name}.entitlements")),
        ("CODE_SIGN_STYLE", "Automatic".to_string()),
        // Not generated: Xcode would rewrite the versions sync_versions copies.
        ("INFOPLIST_FILE", format!("{name}/Info.plist")),
        (
            "LD_RUNPATH_SEARCH_PATHS",
            "(\"$(inherited)\", \"@executable_path/Frameworks\", \"@executable_path/../../Frameworks\", )".to_string(),
        ),
        ("\"LIBRARY_SEARCH_PATHS[arch=arm64]\"", library_search_paths("arm64")),
        ("\"LIBRARY_SEARCH_PATHS[arch=x86_64]\"", library_search_paths("x86_64")),
        // Not libapp.a's path: Xcode would then make this target depend on the
        // app's Rust build phase, while the app depends on this target.
        ("OTHER_LDFLAGS", other_ldflags(app, ext)),
        ("PRODUCT_BUNDLE_IDENTIFIER", quote(&bundle_id)),
        ("PRODUCT_NAME", "\"$(TARGET_NAME)\"".to_string()),
        ("SDKROOT", "iphoneos".to_string()),
        ("SKIP_INSTALL", "YES".to_string()),
        ("TARGETED_DEVICE_FAMILY", "\"1,2\"".to_string()),
        // Xcode only links a target that compiles something, and otherwise
        // embeds an .appex with no executable: this has it generate a source.
        ("VERSIONING_SYSTEM", quote("apple-generic")),
    ];
    if let Some(team) = &app.team {
        settings.push(("DEVELOPMENT_TEAM", quote(team)));
    }
    if let Some(target) = &app.deployment_target {
        settings.push(("IPHONEOS_DEPLOYMENT_TARGET", quote(target)));
    }
    let arch_settings = app
        .arch_settings
        .iter()
        .map(|(key, setting)| (quote(key), value(setting)));
    settings
        .into_iter()
        .map(|(key, value)| (key.to_string(), value))
        .chain(arch_settings)
        .map(|(key, value)| format!("\t\t\t\t{key} = {value};\n"))
        .collect()
}

/// The app's Rust build script, followed by copying the libapp.a it built to
/// where the extension links it from.
fn with_library_copy(script: &str) -> String {
    let copy = "for arch in $ARCHS; do mkdir -p \"$DERIVED_FILE_DIR/rust/$arch\" && cp \"$PROJECT_DIR/Externals/$arch/$CONFIGURATION/libapp.a\" \"$DERIVED_FILE_DIR/rust/$arch/\"; done\n";
    let separator = if script.ends_with('\n') { "" } else { "\n" };
    quote(&format!("{script}{separator}{copy}"))
}

/// `-u` pulls the principal class out of libapp.a, which nothing references:
/// iOS looks it up by name.
fn other_ldflags(app: &AppTarget, ext: &Extension) -> String {
    let link_symbol = format!("_{}", ext.link_symbol);
    let flags: String = ["$(inherited)", "-lapp", "-u", &link_symbol]
        .into_iter()
        .chain(app.system_libraries.iter().map(String::as_str))
        .map(|flag| format!("\"{flag}\", "))
        .collect();
    format!("({flags})")
}

/// The `-l` and `-framework` flags among an `OTHER_LDFLAGS` value.
fn system_libraries(flags: &Value) -> Vec<String> {
    let mut tokens: Box<dyn Iterator<Item = &str>> = match flags {
        Value::Array(flags) => Box::new(flags.iter().filter_map(Value::as_string)),
        Value::String(flags) => Box::new(flags.split_whitespace()),
        _ => Box::new(std::iter::empty()),
    };
    let mut libraries = vec![];
    while let Some(token) = tokens.next() {
        if token.starts_with("-l") {
            libraries.push(token.to_string());
        } else if token == "-framework" || token == "-weak_framework" {
            if let Some(framework) = tokens.next() {
                libraries.extend([token.to_string(), framework.to_string()]);
            }
        }
    }
    libraries
}

fn library_search_paths(arch: &str) -> String {
    format!(
        "(\"$(inherited)\", \"$(DERIVED_FILE_DIR)/rust/{arch}\", \"$(SDKROOT)/usr/lib/swift\", \"$(TOOLCHAIN_DIR)/usr/lib/swift/$(PLATFORM_NAME)\", \"$(TOOLCHAIN_DIR)/usr/lib/swift-5.0/$(PLATFORM_NAME)\", )"
    )
}

/// The `ARCHS`, `VALID_ARCHS` and `EXCLUDED_ARCHS` settings of a build
/// configuration, conditional ones included.
fn arch_settings(settings: &Dictionary) -> Vec<(String, Value)> {
    settings
        .iter()
        .filter(|(key, _)| {
            let base = key.split('[').next().unwrap_or(key);
            ["ARCHS", "VALID_ARCHS", "EXCLUDED_ARCHS"].contains(&base)
        })
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use plist::Value;

    use super::{added_instruction, system_libraries};

    #[test]
    fn keeps_only_system_libraries() {
        let flags = Value::Array(
            [
                "$(inherited)",
                "-force_load",
                "\"$(DERIVED_FILE_DIR)/firebase-categories/libfb-categories.a\"",
                "-lresolv",
                "-framework",
                "Intents",
            ]
            .map(Value::from)
            .to_vec(),
        );
        assert_eq!(
            system_libraries(&flags),
            ["-lresolv", "-framework", "Intents"]
        );
        assert_eq!(system_libraries(&"-lc++ -lz".into()), ["-lc++", "-lz"]);
    }

    #[test]
    fn fails_only_the_archive_that_would_miss_the_extension() {
        let instruction = |action: Option<&str>| added_instruction("Ext", action.map(Into::into));
        assert!(instruction(Some("install")).starts_with("cargo::error="));
        assert!(instruction(Some("build")).starts_with("cargo:warning="));
        assert!(instruction(None).starts_with("cargo:warning="));
    }
}
