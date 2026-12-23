use std::{fs, io, iter::Peekable, str::Chars, vec::IntoIter};

#[derive(Debug, Clone, PartialEq)]
pub struct JailConfig {
    pub exec_path: String,
    pub exec_args: Vec<String>,
    pub use_cgroupv2: bool,
    pub cgroupv2_mount: String,
    pub mem: Controller,
    pub pids: Controller,
    pub net_cls: Controller,
    pub cpu: Controller,
    pub mem_max: i64,
    pub memsw_max: i64,
    pub swap_max: i64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Controller {
    pub mount: String,
    pub parent: String,
    pub in_use: bool,
}

type Fields = Vec<(String, Field)>;

enum Field {
    Scalar(String),
    Block(Fields),
}

impl JailConfig {
    pub fn load(path: &str) -> io::Result<Self> {
        let text = fs::read_to_string(path)?;
        Self::parse(&text)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, format!("{path}: {error}")))
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut tokens = tokenize(text)?.into_iter();
        let fields = parse_fields(&mut tokens, false)?;
        let exec = fields
            .iter()
            .find_map(|(name, field)| match field {
                Field::Block(block) if name == "exec_bin" => Some(block),
                _ => None,
            })
            .ok_or("exec_bin is missing")?;

        let controller = |name: &str, limits: &[&str]| Controller {
            mount: scalar(&fields, &format!("cgroup_{name}_mount"))
                .map_or_else(|| format!("/sys/fs/cgroup/{name}"), Into::into),
            parent: scalar(&fields, &format!("cgroup_{name}_parent"))
                .unwrap_or("NSJAIL")
                .into(),
            in_use: limits.iter().any(|limit| scalar(&fields, limit).is_some()),
        };
        let mut mem = controller(
            "mem",
            &[
                "cgroup_mem_max",
                "cgroup_mem_memsw_max",
                "cgroup_mem_swap_max",
            ],
        );
        if scalar(&fields, "cgroup_mem_mount").is_none() {
            mem.mount = "/sys/fs/cgroup/memory".into();
        }

        Ok(Self {
            exec_path: scalar(exec, "path")
                .ok_or("exec_bin.path is missing")?
                .into(),
            exec_args: exec
                .iter()
                .filter_map(|(name, field)| match field {
                    Field::Scalar(value) if name == "arg" => Some(value.clone()),
                    _ => None,
                })
                .collect(),
            use_cgroupv2: scalar(&fields, "use_cgroupv2") == Some("true"),
            cgroupv2_mount: scalar(&fields, "cgroupv2_mount")
                .unwrap_or("/sys/fs/cgroup")
                .into(),
            pids: controller("pids", &["cgroup_pids_max"]),
            net_cls: controller("net_cls", &["cgroup_net_cls_classid"]),
            cpu: controller("cpu", &["cgroup_cpu_ms_per_sec"]),
            mem,
            mem_max: integer(&fields, "cgroup_mem_max", 0)?,
            memsw_max: integer(&fields, "cgroup_mem_memsw_max", 0)?,
            swap_max: integer(&fields, "cgroup_mem_swap_max", -1)?,
        })
    }
}

fn scalar<'a>(fields: &'a Fields, wanted: &str) -> Option<&'a str> {
    fields.iter().rev().find_map(|(name, field)| match field {
        Field::Scalar(value) if name == wanted => Some(value.as_str()),
        _ => None,
    })
}

fn integer(fields: &Fields, name: &str, default: i64) -> Result<i64, String> {
    scalar(fields, name).map_or(Ok(default), |value| {
        value
            .parse()
            .map_err(|_| format!("{name} must be an integer, got {value}"))
    })
}

#[derive(Debug, PartialEq)]
enum Token {
    Text(String),
    Colon,
    Open,
    Close,
}

fn tokenize(text: &str) -> Result<Vec<Token>, String> {
    let mut chars = text.chars().peekable();
    let mut tokens = Vec::new();
    while let Some(&character) = chars.peek() {
        match character {
            '#' => while chars.next_if(|&c| c != '\n').is_some() {},
            '"' | '\'' => tokens.push(Token::Text(quoted(&mut chars)?)),
            c if c.is_ascii_alphanumeric() || "_-.+".contains(c) => {
                let mut word = String::new();
                while let Some(c) =
                    chars.next_if(|&c| c.is_ascii_alphanumeric() || "_-.+".contains(c))
                {
                    word.push(c);
                }
                tokens.push(Token::Text(word));
            }
            c => {
                chars.next();
                match c {
                    ':' => tokens.push(Token::Colon),
                    '{' => tokens.push(Token::Open),
                    '}' => tokens.push(Token::Close),
                    ',' | ';' => {}
                    c if c.is_whitespace() => {}
                    c => return Err(format!("unexpected character {c:?}")),
                }
            }
        }
    }
    Ok(tokens)
}

fn quoted(chars: &mut Peekable<Chars>) -> Result<String, String> {
    let quote = chars.next();
    let mut value = String::new();
    loop {
        match chars.next() {
            None | Some('\n') => return Err("unterminated string".into()),
            c if c == quote => return Ok(value),
            Some('\\') => match chars.next() {
                Some('n') => value.push('\n'),
                Some('t') => value.push('\t'),
                Some(c @ ('\\' | '"' | '\'')) => value.push(c),
                c => return Err(format!("unsupported escape {c:?}")),
            },
            Some(c) => value.push(c),
        }
    }
}

fn parse_fields(tokens: &mut IntoIter<Token>, nested: bool) -> Result<Fields, String> {
    let mut fields = Vec::new();
    loop {
        let name = match tokens.next() {
            Some(Token::Text(name)) => name,
            Some(Token::Close) if nested => return Ok(fields),
            None if !nested => return Ok(fields),
            token => return Err(format!("expected a field name, got {token:?}")),
        };
        let mut token = tokens.next();
        if token == Some(Token::Colon) {
            token = tokens.next();
        }
        let field = match token {
            Some(Token::Text(value)) => Field::Scalar(value),
            Some(Token::Open) => Field::Block(parse_fields(tokens, true)?),
            token => return Err(format!("expected a value for {name}, got {token:?}")),
        };
        fields.push((name, field));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::languages::{CONFIGS, NODEJS_CONFIG};

    #[test]
    fn shipped_configs_load() {
        for path in CONFIGS {
            let config = JailConfig::load(path).unwrap();
            assert!(config.mem.in_use && config.pids.in_use);
            assert!(!config.cpu.in_use && !config.net_cls.in_use);
            assert_eq!(config.mem.mount, "/sys/fs/cgroup/memory");
            assert_eq!(config.swap_max, 0);
        }
        let node = JailConfig::load(NODEJS_CONFIG).unwrap();
        assert_eq!(node.exec_path, "/usr/bin/node");
        assert_eq!(
            node.exec_args,
            ["--max_old_space_size=512", "--no-warnings"]
        );
    }

    #[test]
    fn missing_values_use_nsjail_defaults() {
        let config = JailConfig::parse(r#"exec_bin { path: "/bin/sh" } # done"#).unwrap();
        assert_eq!(
            (config.mem_max, config.memsw_max, config.swap_max),
            (0, 0, -1)
        );
        assert_eq!(config.mem.mount, "/sys/fs/cgroup/memory");
        assert_eq!(config.cpu.mount, "/sys/fs/cgroup/cpu");
        assert_eq!(config.pids.parent, "NSJAIL");
        assert!(!config.use_cgroupv2);
    }

    #[test]
    fn broken_configs_are_rejected() {
        for text in ["", "exec_bin {", "exec_bin { path: }", "name: \"open", "}"] {
            assert!(JailConfig::parse(text).is_err(), "{text}");
        }
    }
}
