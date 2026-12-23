use std::{
    collections::HashMap,
    fs,
    io::{self, Read},
    path::{Component, Path, PathBuf},
    time::{Duration, Instant, SystemTime},
};

use base64::{
    Engine,
    alphabet::STANDARD as ALPHABET,
    engine::{GeneralPurpose, GeneralPurposeConfig, general_purpose::STANDARD},
};
use glob::{MatchOptions, Pattern};
use serde_json::{Value, json};

const MAX_DEPTH: usize = 200;
const LENIENT: GeneralPurpose = GeneralPurpose::new(
    &ALPHABET,
    GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true),
);

#[derive(Debug, Clone, PartialEq)]
pub struct FileAttachment {
    pub path: String,
    pub content: Vec<u8>,
}

impl FileAttachment {
    pub fn from_json(file: &Value) -> Result<Self, String> {
        let path = file["path"].as_str().unwrap_or_default();
        relative_path(path)?;
        let encoded: Vec<u8> = file["content"]
            .as_str()
            .unwrap_or_default()
            .bytes()
            .filter(|byte| byte.is_ascii_alphanumeric() || b"+/=".contains(byte))
            .collect();
        let content = LENIENT
            .decode(encoded)
            .map_err(|_| format!("Invalid base64 encoding for file '{path}'"))?;
        Ok(Self {
            path: path.into(),
            content,
        })
    }

    pub fn to_json(&self) -> Value {
        json!({
            "path": self.path,
            "size": self.content.len(),
            "content": STANDARD.encode(&self.content),
        })
    }

    pub fn save_to(&self, directory: &Path) -> io::Result<PathBuf> {
        let relative = relative_path(&self.path).map_err(io::Error::other)?;
        let file = directory.join(relative);
        if let Some(parent) = file.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::write(&file, &self.content)?;
        Ok(file)
    }
}

fn relative_path(path: &str) -> Result<PathBuf, String> {
    let error = || format!("File path '{path}' may not traverse beyond root");
    if path.contains('\0') {
        return Err(error());
    }
    let mut resolved = PathBuf::from("home");
    for component in Path::new(path).components() {
        match component {
            Component::Normal(name) => resolved.push(name),
            Component::ParentDir => {
                resolved.pop();
            }
            Component::CurDir => {}
            Component::RootDir | Component::Prefix(_) => {
                return Err(format!("File path '{path}' must be relative"));
            }
        }
    }
    resolved
        .strip_prefix("home")
        .map(Into::into)
        .map_err(|_| error())
}

pub struct Limits<'a> {
    pub count: usize,
    pub total_size: u64,
    pub timeout: Duration,
    pub pattern: &'a Pattern,
}

#[derive(Debug)]
pub enum CollectError {
    Depth,
    Timeout,
    Io(io::Error),
}

impl From<io::Error> for CollectError {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

pub fn collect(
    root: &Path,
    unchanged: &HashMap<PathBuf, SystemTime>,
    limits: &Limits,
) -> Result<Vec<FileAttachment>, CollectError> {
    let started = Instant::now();
    let check_time = || {
        if started.elapsed() > limits.timeout {
            Err(CollectError::Timeout)
        } else {
            Ok(())
        }
    };
    let options = MatchOptions {
        case_sensitive: true,
        require_literal_separator: true,
        require_literal_leading_dot: true,
    };

    let mut found = Vec::new();
    let mut directories = vec![(root.to_path_buf(), 0)];
    while let Some((directory, depth)) = directories.pop() {
        if depth > MAX_DEPTH {
            return Err(CollectError::Depth);
        }
        for entry in fs::read_dir(directory)? {
            check_time()?;
            let entry = entry?;
            let kind = entry.file_type()?;
            let path = entry.path();
            if kind.is_dir() {
                if !entry.file_name().to_string_lossy().starts_with('.') {
                    directories.push((path, depth + 1));
                }
                continue;
            }
            if !kind.is_file() {
                continue;
            }
            if let Some(written) = unchanged.get(&path)
                && entry.metadata()?.modified()? == *written
            {
                continue;
            }
            let relative = path.strip_prefix(root).unwrap_or(&path);
            let parts: Vec<_> = relative.iter().map(|part| part.to_string_lossy()).collect();
            let name = parts.join("/");
            if limits.pattern.matches_with(&name, options) {
                found.push((name, path));
            }
        }
    }
    found.sort();
    found.truncate(limits.count);

    let mut remaining = limits.total_size;
    let mut files = Vec::with_capacity(found.len());
    for (path, location) in found {
        check_time()?;
        let mut content = Vec::new();
        let read = fs::File::open(location)?
            .take(remaining + 1)
            .read_to_end(&mut content)? as u64;
        remaining = remaining
            .checked_sub(read)
            .ok_or_else(|| io::Error::other("output files are larger than the filesystem"))?;
        files.push(FileAttachment { path, content });
    }
    Ok(files)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn collect_from(
        root: &Path,
        count: usize,
        total_size: u64,
    ) -> Result<Vec<String>, CollectError> {
        let limits = Limits {
            count,
            total_size,
            timeout: Duration::from_secs(5),
            pattern: &Pattern::new("**/[!_]*").unwrap(),
        };
        let files = collect(root, &HashMap::new(), &limits)?;
        Ok(files.into_iter().map(|file| file.path).collect())
    }

    fn write(root: &Path, path: &str) {
        let file = FileAttachment {
            path: path.into(),
            content: b"data".to_vec(),
        };
        file.save_to(root).unwrap();
    }

    #[test]
    fn paths_are_kept_inside_home() {
        for path in [
            "file.txt",
            "./0.jpg",
            "folder/../hm",
            "a/but/../not/../root",
            "../home/x",
        ] {
            assert!(relative_path(path).is_ok(), "{path}");
        }
        for path in [
            "../secrets",
            "dir/../../secrets",
            "dir/var/../../../file",
            "a\0b",
        ] {
            assert!(relative_path(path).is_err(), "{path}");
        }
        assert_eq!(relative_path("../home/x").unwrap(), Path::new("x"));
    }

    #[test]
    fn base64_is_decoded_like_python() {
        let decode = |content: &str| {
            FileAttachment::from_json(&json!({"path": "a", "content": content}))
                .map(|file| file.content)
        };
        assert_eq!(decode("aGVs\nbG8=").unwrap(), b"hello");
        assert_eq!(decode("").unwrap(), b"");
        assert_eq!(
            decode("aGVsbG8").unwrap_err(),
            "Invalid base64 encoding for file 'a'"
        );
    }

    #[test]
    fn output_is_filtered_sorted_and_limited() {
        let root = tempfile::tempdir().unwrap();
        for path in [
            "b.txt",
            "a/c.txt",
            "_skip.txt",
            ".hidden",
            ".git/config",
            "_dir/kept",
        ] {
            write(root.path(), path);
        }
        assert_eq!(
            collect_from(root.path(), 100, 100).unwrap(),
            ["_dir/kept", "a/c.txt", "b.txt"]
        );
        assert_eq!(collect_from(root.path(), 1, 100).unwrap(), ["_dir/kept"]);
        assert!(matches!(
            collect_from(root.path(), 100, 11),
            Err(CollectError::Io(_))
        ));
    }

    #[test]
    fn unchanged_uploads_are_left_out() {
        let root = tempfile::tempdir().unwrap();
        write(root.path(), "input.txt");
        write(root.path(), "output.txt");
        let input = root.path().join("input.txt");
        let modified = fs::metadata(&input).unwrap().modified().unwrap();
        let limits = Limits {
            count: 100,
            total_size: 100,
            timeout: Duration::from_secs(5),
            pattern: &Pattern::new("**/[!_]*").unwrap(),
        };
        let files = collect(root.path(), &HashMap::from([(input, modified)]), &limits).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].path, "output.txt");
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_followed() {
        let root = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink("/etc/passwd", root.path().join("passwd")).unwrap();
        std::os::unix::fs::symlink("/etc", root.path().join("etc")).unwrap();
        assert!(
            collect_from(root.path(), 100, 1_000_000)
                .unwrap()
                .is_empty()
        );
    }
}
