//! The Xcode project: finding the app's target and adding the extension's.

use std::{
    fs,
    path::{Path, PathBuf},
};

use crate::{
    files,
    pbxproj::{
        append_to_list, field, group_named, insert_object, list, object, object_id, objects,
        setting_values,
    },
    Extension,
};

pub(crate) fn pbxproj_path(project_dir: &Path, app_name: &str) -> PathBuf {
    project_dir
        .join(format!("{app_name}.xcodeproj"))
        .join("project.pbxproj")
}

pub(crate) fn ensure(project_dir: &Path, app_name: &str, ext: &Extension) -> Result<(), String> {
    let pbxproj_path = pbxproj_path(project_dir, app_name);
    let pbxproj = fs::read_to_string(&pbxproj_path).map_err(|e| e.to_string())?;
    if has_extension(&pbxproj, project_dir, ext) {
        return files::sync_versions(project_dir, app_name, ext);
    }

    let app = AppTarget::find(&pbxproj).ok_or("no application target in project.pbxproj")?;
    files::write_extension_files(project_dir, app_name, &app, ext)?;
    let pbxproj = add_target(pbxproj, &app, ext);
    fs::write(&pbxproj_path, pbxproj).map_err(|e| e.to_string())?;
    files::sync_versions(project_dir, app_name, ext)?;
    println!(
        "cargo:warning=Added the {} extension to {}; it is built from the next build",
        ext.target,
        pbxproj_path.display()
    );
    Ok(())
}

/// Whether some target already is such an extension, ours or one the app
/// wrote itself.
fn has_extension(pbxproj: &str, project_dir: &Path, ext: &Extension) -> bool {
    setting_values(pbxproj, "INFOPLIST_FILE").any(|info_plist| {
        fs::read_to_string(project_dir.join(info_plist.trim_matches('"')))
            .is_ok_and(|plist| plist.contains(ext.extension_point))
    })
}

pub(crate) struct AppTarget {
    id: String,
    bundle_id: String,
    team: Option<String>,
    deployment_target: Option<String>,
    /// libapp.a is only built for the app's architectures.
    arch_settings: String,
    rust_build_script: Option<String>,
    /// What libapp.a needs from the system, which the app links it with.
    system_libraries: Vec<String>,
}

impl AppTarget {
    fn find(pbxproj: &str) -> Option<Self> {
        let (id, block) = objects(pbxproj, "PBXNativeTarget")
            .find(|(_, block)| block.contains("\"com.apple.product-type.application\""))?;
        let config_list = field(block, "buildConfigurationList")?;
        let configs = list(object(pbxproj, &config_list)?, "buildConfigurations");
        let settings = |key| {
            configs
                .iter()
                .find_map(|config| object(pbxproj, config).and_then(|c| field(c, key)))
        };
        let rust_build_script = list(block, "buildPhases").into_iter().find_map(|phase| {
            let phase = object(pbxproj, &phase)?;
            phase
                .contains("tauri ios xcode-script")
                .then(|| field(phase, "shellScript"))?
        });
        let arch_settings = configs
            .first()
            .and_then(|config| object(pbxproj, config))
            .map(arch_settings)
            .unwrap_or_default();
        Some(Self {
            id,
            arch_settings,
            bundle_id: settings("PRODUCT_BUNDLE_IDENTIFIER")?,
            team: settings("DEVELOPMENT_TEAM"),
            deployment_target: settings("IPHONEOS_DEPLOYMENT_TARGET"),
            rust_build_script,
            system_libraries: settings("OTHER_LDFLAGS")
                .map(|flags| system_libraries(&flags))
                .unwrap_or_default(),
        })
    }
}

impl AppTarget {
    pub(crate) fn bundle_id(&self) -> &str {
        self.bundle_id.trim_matches('"')
    }
}

fn add_target(mut pbxproj: String, app: &AppTarget, ext: &Extension) -> String {
    let name = ext.target;
    let stub_file = format!("{}.c", ext.principal_class);
    let id = |part: &str| object_id(&app.bundle_id, &format!("{name}-{part}"));
    let (target, product, embed_file, embed_phase) = (
        id("target"),
        id("product"),
        id("embed-file"),
        id("embed-phase"),
    );
    let (proxy, dependency, config_list) = (id("proxy"), id("dependency"), id("config-list"));
    let (group, stub, stub_build) = (id("group"), id("stub"), id("stub-build"));
    let (rust_phase, sources_phase, frameworks_phase) = (
        id("rust-phase"),
        id("sources-phase"),
        id("frameworks-phase"),
    );
    let root_object = field(&pbxproj, "rootObject").unwrap_or_default();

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
            "\t\t{product} /* {name}.appex */ = {{isa = PBXFileReference; explicitFileType = \"wrapper.app-extension\"; includeInIndex = 0; path = {name}.appex; sourceTree = BUILT_PRODUCTS_DIR; }};\n\t\t{stub} /* {stub_file} */ = {{isa = PBXFileReference; lastKnownFileType = sourcecode.c.c; path = {stub_file}; sourceTree = \"<group>\"; }};\n"
        ),
    );
    insert_object(
        &mut pbxproj,
        "PBXBuildFile",
        &format!(
            "\t\t{embed_file} /* {name}.appex in Embed Foundation Extensions */ = {{isa = PBXBuildFile; fileRef = {product} /* {name}.appex */; settings = {{ATTRIBUTES = (RemoveHeadersOnCopy, ); }}; }};\n\t\t{stub_build} /* {stub_file} in Sources */ = {{isa = PBXBuildFile; fileRef = {stub} /* {stub_file} */; }};\n"
        ),
    );
    insert_object(
        &mut pbxproj,
        "PBXGroup",
        &format!(
            "\t\t{group} /* {name} */ = {{\n\t\t\tisa = PBXGroup;\n\t\t\tchildren = (\n\t\t\t\t{stub} /* {stub_file} */,\n\t\t\t);\n\t\t\tpath = {name};\n\t\t\tsourceTree = \"<group>\";\n\t\t}};\n"
        ),
    );
    insert_object(
        &mut pbxproj,
        "PBXSourcesBuildPhase",
        &format!(
            "\t\t{sources_phase} /* Sources */ = {{\n\t\t\tisa = PBXSourcesBuildPhase;\n\t\t\tbuildActionMask = 2147483647;\n\t\t\tfiles = (\n\t\t\t\t{stub_build} /* {stub_file} in Sources */,\n\t\t\t);\n\t\t\trunOnlyForDeploymentPostprocessing = 0;\n\t\t}};\n"
        ),
    );
    insert_object(
        &mut pbxproj,
        "PBXFrameworksBuildPhase",
        &format!(
            "\t\t{frameworks_phase} /* Frameworks */ = {{\n\t\t\tisa = PBXFrameworksBuildPhase;\n\t\t\tbuildActionMask = 2147483647;\n\t\t\tfiles = (\n\t\t\t);\n\t\t\trunOnlyForDeploymentPostprocessing = 0;\n\t\t}};\n"
        ),
    );
    insert_object(
        &mut pbxproj,
        "PBXCopyFilesBuildPhase",
        &format!(
            "\t\t{embed_phase} /* Embed Foundation Extensions */ = {{\n\t\t\tisa = PBXCopyFilesBuildPhase;\n\t\t\tbuildActionMask = 2147483647;\n\t\t\tdstPath = \"\";\n\t\t\tdstSubfolderSpec = 13;\n\t\t\tfiles = (\n\t\t\t\t{embed_file} /* {name}.appex in Embed Foundation Extensions */,\n\t\t\t);\n\t\t\tname = \"Embed Foundation Extensions\";\n\t\t\trunOnlyForDeploymentPostprocessing = 0;\n\t\t}};\n"
        ),
    );
    insert_object(
        &mut pbxproj,
        "PBXContainerItemProxy",
        &format!(
            "\t\t{proxy} /* PBXContainerItemProxy */ = {{\n\t\t\tisa = PBXContainerItemProxy;\n\t\t\tcontainerPortal = {root_object} /* Project object */;\n\t\t\tproxyType = 1;\n\t\t\tremoteGlobalIDString = {target};\n\t\t\tremoteInfo = {name};\n\t\t}};\n"
        ),
    );
    insert_object(
        &mut pbxproj,
        "PBXTargetDependency",
        &format!(
            "\t\t{dependency} /* PBXTargetDependency */ = {{\n\t\t\tisa = PBXTargetDependency;\n\t\t\ttarget = {target} /* {name} */;\n\t\t\ttargetProxy = {proxy} /* PBXContainerItemProxy */;\n\t\t}};\n"
        ),
    );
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
            "\t\t{target} /* {name} */ = {{\n\t\t\tisa = PBXNativeTarget;\n\t\t\tbuildConfigurationList = {config_list} /* Build configuration list for PBXNativeTarget \"{name}\" */;\n\t\t\tbuildPhases = (\n{phases}\t\t\t);\n\t\t\tbuildRules = (\n\t\t\t);\n\t\t\tdependencies = (\n\t\t\t);\n\t\t\tname = {name};\n\t\t\tproductName = {name};\n\t\t\tproductReference = {product} /* {name}.appex */;\n\t\t\tproductType = \"com.apple.product-type.app-extension\";\n\t\t}};\n"
        ),
    );

    append_to_list(
        &mut pbxproj,
        &app.id,
        "buildPhases",
        &format!("{embed_phase} /* Embed Foundation Extensions */"),
    );
    append_to_list(
        &mut pbxproj,
        &app.id,
        "dependencies",
        &format!("{dependency} /* PBXTargetDependency */"),
    );
    append_to_list(
        &mut pbxproj,
        &root_object,
        "targets",
        &format!("{target} /* {name} */"),
    );
    if let Some(products) = group_named(&pbxproj, "Products") {
        append_to_list(
            &mut pbxproj,
            &products,
            "children",
            &format!("{product} /* {name}.appex */"),
        );
    }
    if let Some(main_group) = object(&pbxproj, &root_object).and_then(|p| field(p, "mainGroup")) {
        append_to_list(
            &mut pbxproj,
            &main_group,
            "children",
            &format!("{group} /* {name} */"),
        );
    }
    pbxproj
}

fn build_settings(app: &AppTarget, ext: &Extension) -> String {
    let name = ext.target;
    let bundle_id = format!("{}.{name}", app.bundle_id.trim_matches('"'));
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
        ("OTHER_LDFLAGS", other_ldflags(app)),
        ("PRODUCT_BUNDLE_IDENTIFIER", format!("\"{bundle_id}\"")),
        ("PRODUCT_NAME", "\"$(TARGET_NAME)\"".to_string()),
        ("SDKROOT", "iphoneos".to_string()),
        ("SKIP_INSTALL", "YES".to_string()),
        ("TARGETED_DEVICE_FAMILY", "\"1,2\"".to_string()),
    ];
    if let Some(team) = &app.team {
        settings.push(("DEVELOPMENT_TEAM", team.clone()));
    }
    if let Some(target) = &app.deployment_target {
        settings.push(("IPHONEOS_DEPLOYMENT_TARGET", target.clone()));
    }
    let settings: String = settings
        .into_iter()
        .map(|(key, value)| format!("\t\t\t\t{key} = {value};\n"))
        .collect();
    settings + &app.arch_settings
}

/// The app's Rust build script, followed by copying the libapp.a it built to
/// where the extension links it from.
fn with_library_copy(script: &str) -> String {
    let copy = "for arch in $ARCHS; do mkdir -p \\\"$DERIVED_FILE_DIR/rust/$arch\\\" && cp \\\"$PROJECT_DIR/Externals/$arch/$CONFIGURATION/libapp.a\\\" \\\"$DERIVED_FILE_DIR/rust/$arch/\\\"; done\\n";
    match script.strip_suffix('"') {
        Some(quoted) => format!("{quoted}\\n{copy}\""),
        None => format!("\"{script}\\n{copy}\""),
    }
}

fn other_ldflags(app: &AppTarget) -> String {
    let flags: String = ["$(inherited)", "-lapp"]
        .into_iter()
        .chain(app.system_libraries.iter().map(String::as_str))
        .map(|flag| format!("\"{flag}\", "))
        .collect();
    format!("({flags})")
}

/// The `-l` and `-framework` flags among an `OTHER_LDFLAGS` value.
fn system_libraries(flags: &str) -> Vec<String> {
    let mut tokens = flags
        .split(|c: char| c.is_whitespace() || c == ',' || c == '(' || c == ')')
        .map(|token| token.trim_matches(['"', '\\']))
        .filter(|token| !token.is_empty());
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
/// configuration, verbatim.
fn arch_settings(config: &str) -> String {
    let mut settings = String::new();
    let mut lines = config.lines();
    while let Some(line) = lines.next() {
        let key = line.trim_start().trim_start_matches('"');
        if !["ARCHS", "VALID_ARCHS", "EXCLUDED_ARCHS"]
            .iter()
            .any(|arch_key| {
                key.starts_with(&format!("{arch_key} ")) || key.starts_with(&format!("{arch_key}["))
            })
        {
            continue;
        }
        settings.push_str(line);
        settings.push('\n');
        if line.trim_end().ends_with('(') {
            for line in lines.by_ref() {
                settings.push_str(line);
                settings.push('\n');
                if line.trim() == ");" {
                    break;
                }
            }
        }
    }
    settings
}

#[cfg(test)]
mod tests {
    use super::system_libraries;

    #[test]
    fn keeps_only_system_libraries() {
        let flags = "(\n\t\t\t\t\t\"$(inherited)\",\n\t\t\t\t\t\"-force_load\",\n\t\t\t\t\t\"\\\"$(DERIVED_FILE_DIR)/firebase-categories/libfb-categories.a\\\"\",\n\t\t\t\t\t\"-lresolv\",\n\t\t\t\t\t\"-framework\",\n\t\t\t\t\t\"Intents\",\n\t\t\t\t)";
        assert_eq!(
            system_libraries(flags),
            ["-lresolv", "-framework", "Intents"]
        );
        assert_eq!(system_libraries("\"-lc++ -lz\""), ["-lc++", "-lz"]);
    }
}
