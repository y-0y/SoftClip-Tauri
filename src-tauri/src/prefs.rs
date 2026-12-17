//! v0.2 preference names and validation. A malformed file is not a first run.
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::{
    fs::File,
    io::{Read, Write},
    path::Path,
};

const FILE: &str = "preferences.json";
const LIMIT: usize = 16 * 1024;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct Preferences {
    pub welcome_done: bool,
    pub ever_enabled: bool,
    pub recording: bool,
    pub auto_paste: bool,
    pub shortcut: String,
    pub exclusions: Vec<String>,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            welcome_done: false,
            ever_enabled: false,
            recording: false,
            auto_paste: false,
            shortcut: "Ctrl+Alt+V".into(),
            exclusions: Vec::new(),
        }
    }
}

impl Preferences {
    fn normalized(mut self) -> Result<Self> {
        self.recording &= self.ever_enabled;
        self.shortcut = shortcut(&self.shortcut)?.0;
        self.exclusions = exclusions(&self.exclusions)?;
        Ok(self)
    }

    pub fn read(bootstrap: &Path) -> Result<Self> {
        read_json::<Self>(&bootstrap.join(FILE), LIMIT)?
            .unwrap_or_default()
            .normalized()
    }

    pub fn write(&self, bootstrap: &Path) -> Result<()> {
        let value = self.clone().normalized()?;
        std::fs::create_dir_all(bootstrap)?;
        write_json(&bootstrap.join(FILE), &value, LIMIT)
    }
}

pub fn shortcut(value: &str) -> Result<(String, u32, u32)> {
    let parts: Vec<_> = value.split('+').map(str::trim).collect();
    ensure!(
        value.encode_utf16().count() <= 64 && (3..=4).contains(&parts.len()),
        "快捷键需要两至三个修饰键和一个字母"
    );
    let (key, modifiers) = parts.split_last().unwrap();
    ensure!(
        key.len() == 1 && key.as_bytes()[0].is_ascii_alphabetic(),
        "请选择 A 至 Z"
    );
    let key = key.as_bytes()[0].to_ascii_uppercase();
    let keys = [("Ctrl", 2), ("Alt", 1), ("Shift", 4)];
    let mut mask = 0;
    for name in modifiers {
        let (_, bit) = keys
            .iter()
            .find(|(key, _)| key.eq_ignore_ascii_case(name))
            .ok_or_else(|| anyhow::anyhow!("仅支持 Ctrl、Alt 和 Shift"))?;
        ensure!(mask & bit == 0, "修饰键重复");
        mask |= bit;
    }
    let mut label = String::new();
    for (name, bit) in keys {
        if mask & bit != 0 {
            label.push_str(name);
            label.push('+');
        }
    }
    label.push(key as char);
    Ok((label, mask, key.into()))
}

pub fn exclusions(values: &[String]) -> Result<Vec<String>> {
    ensure!(values.len() <= 32, "最多排除 32 个应用");
    let mut names = Vec::new();
    for raw in values {
        let mut name = raw.trim().to_lowercase();
        ensure!(
            name.starts_with(char::is_alphanumeric)
                && name
                    .chars()
                    .all(|c| c.is_alphanumeric() || " ._()-".contains(c))
                && !name.ends_with('.')
                && !name.contains(".."),
            "请填写不带路径的应用名"
        );
        if !name.ends_with(".exe") {
            name.push_str(".exe");
        }
        // Validate the stored value too, so it can always be read by v0.2.
        ensure!(name.encode_utf16().count() <= 70, "应用名过长");
        names.push(name);
    }
    names.sort_unstable();
    names.dedup();
    Ok(names)
}

pub(crate) fn read_json<T: DeserializeOwned>(path: &Path, limit: usize) -> Result<Option<T>> {
    if !crate::location::regular_file(path)? {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(limit as u64 + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() <= limit, "配置文件过大");
    Ok(Some(serde_json::from_slice(
        bytes.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(&bytes),
    )?))
}

pub(crate) fn write_json(path: &Path, value: &impl Serialize, limit: usize) -> Result<()> {
    let bytes = serde_json::to_vec_pretty(value)?;
    ensure!(bytes.len() <= limit, "配置文件过大");
    crate::location::regular_file(path)?;
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
    tmp.write_all(&bytes)?;
    tmp.as_file().sync_all()?;
    // Same-directory, atomic replacement. No fallible operations after this point.
    tmp.persist(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    #[test]
    fn explicit_consent_and_fail_closed() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        let file = root.join(FILE);
        let mut p = Preferences::read(root)?;
        assert!(!p.recording && !p.ever_enabled && !p.auto_paste && !p.welcome_done);
        fs::write(
            &file,
            r#"{"WelcomeDone":true,"EverEnabled":false,"Recording":true,"AutoPaste":false,"Shortcut":"alt + CTRL + b","Exclusions":[" One ","ONE.exe","中文(1)"]}"#,
        )?;
        p = Preferences::read(root)?;
        assert!(!p.recording && p.welcome_done);
        assert_eq!(p.shortcut, "Ctrl+Alt+B");
        assert_eq!(p.exclusions, ["one.exe", "中文(1).exe"]);
        p.ever_enabled = true;
        p.recording = true;
        p.write(root)?;
        assert!(Preferences::read(root)? == p);
        p.exclusions = vec!["bad/name".into()];
        assert!(p.write(root).is_err());
        assert!(Preferences::read(root)?.recording);
        for bad in ["{", "null", "{}", &" ".repeat(LIMIT + 1)] {
            fs::write(&file, bad)?;
            assert!(Preferences::read(root).is_err());
        }
        Ok(())
    }
    #[test]
    fn keyboard_and_exclusions() {
        assert_eq!(
            shortcut("Shift+alt+CTRL+v").unwrap(),
            ("Ctrl+Alt+Shift+V".into(), 7, 86)
        );
        for key in [
            "Ctrl+V",
            "Ctrl+Ctrl+D",
            "Alt+Win+X",
            "Alt+Shift+5",
            "Ctrl+Shift+AA",
        ] {
            assert!(shortcut(key).is_err());
        }
        for name in ["", ".", ".hidden", "one..two", "a.", "C:\\a.exe", "a*"] {
            assert!(exclusions(&[name.into()]).is_err());
        }
        assert!(exclusions(&vec!["a".into(); 33]).is_err());
    }
}
