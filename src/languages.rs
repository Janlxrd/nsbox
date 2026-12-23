pub const PYTHON_CONFIG: &str = "config/nsbox_py.cfg";
pub const NODEJS_CONFIG: &str = "config/nsbox_js.cfg";
pub const TOOLCHAIN_CONFIG: &str = "config/nsbox_toolchain.cfg";
pub const CONFIGS: [&str; 3] = [PYTHON_CONFIG, NODEJS_CONFIG, TOOLCHAIN_CONFIG];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Language {
    pub config: &'static str,
    pub default_arg: &'static str,
}

pub const NAMES: [&str; 24] = [
    "bash",
    "c",
    "c#",
    "c++",
    "cpp",
    "cs",
    "csharp",
    "go",
    "java",
    "javascript",
    "js",
    "lua",
    "node",
    "nodejs",
    "perl",
    "php",
    "py",
    "python",
    "python3",
    "rb",
    "rs",
    "ruby",
    "rust",
    "sh",
];

pub fn find(name: &str) -> Option<Language> {
    let (config, default_arg) = match name {
        "python" | "python3" | "py" => (PYTHON_CONFIG, "-c"),
        "nodejs" | "node" | "javascript" | "js" => (NODEJS_CONFIG, "-e"),
        "c" => (TOOLCHAIN_CONFIG, "c"),
        "cpp" | "c++" => (TOOLCHAIN_CONFIG, "cpp"),
        "csharp" | "c#" | "cs" => (TOOLCHAIN_CONFIG, "csharp"),
        "rust" | "rs" => (TOOLCHAIN_CONFIG, "rust"),
        "go" => (TOOLCHAIN_CONFIG, "go"),
        "java" => (TOOLCHAIN_CONFIG, "java"),
        "ruby" | "rb" => (TOOLCHAIN_CONFIG, "ruby"),
        "php" => (TOOLCHAIN_CONFIG, "php"),
        "perl" => (TOOLCHAIN_CONFIG, "perl"),
        "lua" => (TOOLCHAIN_CONFIG, "lua"),
        "bash" | "sh" => (TOOLCHAIN_CONFIG, "bash"),
        _ => return None,
    };
    Some(Language {
        config,
        default_arg,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_name_resolves() {
        assert!(NAMES.iter().all(|name| find(name).is_some()));
        assert!(NAMES.is_sorted());
        assert_eq!(find("cobol"), None);
    }
}
