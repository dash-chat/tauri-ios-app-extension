//! Editing project.pbxproj as text: inserting objects and list entries, in
//! the format Xcode writes.

use std::hash::{Hash, Hasher};

use plist::Value;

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

/// Adds `entry` to the end of the list `key` of the object `object_id`.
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

fn object_start(pbxproj: &str, id: &str) -> Option<usize> {
    pbxproj.find(&format!("\n\t\t{id} ")).map(|at| at + 1)
}

/// `string` as Xcode writes it: bare when it can be, quoted otherwise.
pub(crate) fn quote(string: &str) -> String {
    if !string.is_empty()
        && string
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "_$./".contains(c))
    {
        return string.to_string();
    }
    let mut quoted = String::from('"');
    for c in string.chars() {
        match c {
            '"' => quoted.push_str("\\\""),
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '\t' => quoted.push_str("\\t"),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    quoted
}

/// A build setting's value as Xcode writes it.
pub(crate) fn value(value: &Value) -> String {
    match value {
        Value::Array(values) => {
            let values: String = values
                .iter()
                .filter_map(Value::as_string)
                .map(|value| format!("\t\t\t\t\t{},\n", quote(value)))
                .collect();
            format!("(\n{values}\t\t\t\t)")
        }
        value => quote(value.as_string().unwrap_or_default()),
    }
}
