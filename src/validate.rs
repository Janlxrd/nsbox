use serde_json::{Map, Value};

use crate::languages::NAMES;

const PATH_PATTERN: &str = r"^(?!/)(?!.*\\0).*$";

pub fn eval_request(body: &Value) -> Result<(), String> {
    let object = expect_object(body)?;
    if !object.contains_key("language")
        || !(object.contains_key("input") || object.contains_key("args"))
    {
        return Err(format!(
            "{} is not valid under any of the given schemas",
            repr(body)
        ));
    }

    let language = &object["language"];
    let name = expect_string(language)?;
    if !NAMES.contains(&name) {
        let names = NAMES.map(repr_str).join(", ");
        return Err(format!("{} is not one of [{names}]", repr(language)));
    }
    if let Some(input) = object.get("input") {
        expect_string(input)?;
    }
    let args = object.get("args").map(expect_array).transpose()?;
    let files = object.get("files").map(expect_array).transpose()?;

    for arg in args.into_iter().flatten() {
        expect_string(arg)?;
    }
    for file in files.into_iter().flatten() {
        let file = expect_object(file)?;
        let path = file.get("path").ok_or("'path' is a required property")?;
        if !path_matches(expect_string(path)?) {
            return Err(format!(
                "{} does not match {}",
                repr(path),
                repr_str(PATH_PATTERN)
            ));
        }
        if let Some(content) = file.get("content") {
            expect_string(content)?;
        }
    }
    Ok(())
}

fn path_matches(path: &str) -> bool {
    let line = path.strip_suffix('\n').unwrap_or(path);
    !line.starts_with('/') && !line.contains(r"\0") && !line.contains('\n')
}

fn type_error(value: &Value, expected: &str) -> String {
    format!("{} is not of type '{expected}'", repr(value))
}

fn expect_object(value: &Value) -> Result<&Map<String, Value>, String> {
    value.as_object().ok_or_else(|| type_error(value, "object"))
}

fn expect_array(value: &Value) -> Result<&Vec<Value>, String> {
    value.as_array().ok_or_else(|| type_error(value, "array"))
}

fn expect_string(value: &Value) -> Result<&str, String> {
    value.as_str().ok_or_else(|| type_error(value, "string"))
}

fn repr(value: &Value) -> String {
    match value {
        Value::Null => "None".into(),
        Value::Bool(true) => "True".into(),
        Value::Bool(false) => "False".into(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => repr_str(text),
        Value::Array(items) => {
            let items: Vec<_> = items.iter().map(repr).collect();
            format!("[{}]", items.join(", "))
        }
        Value::Object(items) => {
            let items: Vec<_> = items
                .iter()
                .map(|(key, value)| format!("{}: {}", repr_str(key), repr(value)))
                .collect();
            format!("{{{}}}", items.join(", "))
        }
    }
}

fn repr_str(text: &str) -> String {
    let quote = if text.contains('\'') && !text.contains('"') {
        '"'
    } else {
        '\''
    };
    let mut result = String::from(quote);
    for character in text.chars() {
        match character {
            '\\' => result.push_str(r"\\"),
            '\n' => result.push_str(r"\n"),
            '\r' => result.push_str(r"\r"),
            '\t' => result.push_str(r"\t"),
            c if c == quote => {
                result.push('\\');
                result.push(c);
            }
            c if c.is_ascii_control() => result.push_str(&format!("\\x{:02x}", c as u32)),
            c => result.push(c),
        }
    }
    result.push(quote);
    result
}
