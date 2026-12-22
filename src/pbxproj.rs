//! Reading and editing project.pbxproj as text.

use std::hash::{Hash, Hasher};

/// Stable across builds, so a target added twice would collide rather than
/// duplicate.
pub(crate) fn object_id(seed: &str, name: &str) -> String {
    let mut hasher = Fnv(0xcbf29ce484222325);
    (seed, name).hash(&mut hasher);
    let a = hasher.finish();
    "tauri-ios-app-extension".hash(&mut hasher);
    format!("{:016X}{:08X}", a, hasher.finish() as u32)
}

struct Fnv(u64);

impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ *byte as u64).wrapping_mul(0x100000001b3);
        }
    }
}

pub(crate) fn insert_object(pbxproj: &mut String, isa: &str, object: &str) {
    let end = format!("/* End {isa} section */");
    match pbxproj.find(&end) {
        Some(at) => pbxproj.insert_str(at, object),
        None => {
            let at = pbxproj
                .find("/* Begin ")
                .expect("no sections in project.pbxproj");
            pbxproj.insert_str(at, &format!("/* Begin {isa} section */\n{object}{end}\n\n"));
        }
    }
}

pub(crate) fn append_to_list(pbxproj: &mut String, object_id: &str, key: &str, entry: &str) {
    let Some(start) = object_start(pbxproj, object_id) else {
        return;
    };
    let Some(list) = pbxproj[start..].find(&format!("\t{key} = (")) else {
        return;
    };
    let close = pbxproj[start + list..].find(");").unwrap() + start + list;
    let line_start = pbxproj[..close].rfind('\n').unwrap() + 1;
    pbxproj.insert_str(line_start, &format!("\t\t\t\t{entry},\n"));
}

pub(crate) fn objects<'a>(pbxproj: &'a str, isa: &str) -> impl Iterator<Item = (String, &'a str)> {
    let section = pbxproj
        .split_once(&format!("/* Begin {isa} section */"))
        .and_then(|(_, rest)| rest.split_once(&format!("/* End {isa} section */")))
        .map_or("", |(section, _)| section);
    section.split("\n\t\t};").filter_map(|block| {
        let block = block.trim_start_matches(['\n', '\t']);
        let id = block.split_whitespace().next()?.to_string();
        Some((id, block))
    })
}

pub(crate) fn object_start(pbxproj: &str, id: &str) -> Option<usize> {
    pbxproj.find(&format!("\n\t\t{id} ")).map(|at| at + 1)
}

pub(crate) fn object<'a>(pbxproj: &'a str, id: &str) -> Option<&'a str> {
    let start = object_start(pbxproj, id)?;
    let end = pbxproj[start..].find("\n\t\t};")? + start;
    Some(&pbxproj[start..end])
}

pub(crate) fn group_named(pbxproj: &str, name: &str) -> Option<String> {
    objects(pbxproj, "PBXGroup")
        .find(|(_, block)| block.contains(&format!("\tname = {name};")))
        .map(|(id, _)| id)
}

pub(crate) fn field(block: &str, key: &str) -> Option<String> {
    setting_values(block, key).next().map(str::to_string)
}

pub(crate) fn setting_values<'a>(
    block: &'a str,
    key: &'a str,
) -> impl Iterator<Item = &'a str> + 'a {
    let pattern = format!("\t{key} = ");
    let starts: Vec<usize> = block
        .match_indices(&pattern)
        .map(|(at, _)| at + pattern.len())
        .collect();
    starts.into_iter().filter_map(move |at| {
        let value = &block[at..];
        let end = if value.starts_with('"') {
            closing_quote(value)? + 1
        } else {
            value.find(';')?
        };
        Some(value[..end].split(" /*").next().unwrap_or("").trim())
    })
}

/// The index of the quote closing the string `value` starts with.
pub(crate) fn closing_quote(value: &str) -> Option<usize> {
    let mut escaped = false;
    for (at, c) in value.char_indices().skip(1) {
        match c {
            '\\' if !escaped => escaped = true,
            '"' if !escaped => return Some(at),
            _ => escaped = false,
        }
    }
    None
}

pub(crate) fn list(block: &str, key: &str) -> Vec<String> {
    let Some(start) = block.find(&format!("\t{key} = (")) else {
        return vec![];
    };
    let rest = &block[start..];
    let rest = &rest[rest.find('(').unwrap() + 1..rest.find(");").unwrap_or(rest.len())];
    rest.split(',')
        .filter_map(|entry| entry.split_whitespace().next())
        .map(str::to_string)
        .collect()
}
