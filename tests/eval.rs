use std::{env, thread, time::Duration};

use serde_json::{Value, json};

fn eval(body: Value) -> Value {
    let url = env::var("NSBOX_URL").expect("NSBOX_URL must point to a running nsbox");
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .into();
    let mut response = agent
        .post(format!("{url}/eval"))
        .header("Content-Type", "application/json")
        .send(body.to_string())
        .unwrap();
    let text = response.body_mut().read_to_string().unwrap();
    assert_eq!(response.status(), 200, "{text}");
    serde_json::from_str(&text).unwrap()
}

fn python(code: &str) -> Value {
    eval(json!({"language": "python", "input": code}))
}

fn prints_hello(language: &str, code: &str) {
    let result = eval(json!({"language": language, "input": code}));
    assert_eq!(result["stdout"], "hello\n", "{result}");
    assert_eq!(result["returncode"], 0, "{result}");
}

macro_rules! language_tests {
    ($($name:ident: $language:literal => $code:literal,)*) => {
        $(
            #[test]
            #[ignore = "needs a running nsbox"]
            fn $name() {
                prints_hello($language, $code);
            }
        )*
    };
}

language_tests! {
    runs_python: "python" => "print('hello')",
    runs_nodejs: "nodejs" => "console.log('hello')",
    runs_c: "c" => "#include <stdio.h>\nint main() { puts(\"hello\"); }",
    runs_cpp: "cpp" => "#include <iostream>\nint main() { std::cout << \"hello\\n\"; }",
    runs_csharp: "csharp" => "class Program { static void Main() { System.Console.WriteLine(\"hello\"); } }",
    runs_rust: "rust" => "fn main() { println!(\"hello\"); }",
    runs_go: "go" => "package main\nimport \"fmt\"\nfunc main() { fmt.Println(\"hello\") }",
    runs_java: "java" => "class Main { public static void main(String[] a) { System.out.println(\"hello\"); } }",
    runs_ruby: "ruby" => "puts 'hello'",
    runs_php: "php" => "<?php echo \"hello\\n\";",
    runs_perl: "perl" => "print \"hello\\n\";",
    runs_lua: "lua" => "print('hello')",
    runs_bash: "bash" => "echo hello",
}

#[test]
#[ignore = "needs a running nsbox"]
fn files_can_be_sent_and_received() {
    let result = eval(json!({
        "language": "python",
        "args": ["main.py"],
        "files": [
            {"path": "main.py", "content": "ZnJvbSBtb2QgaW1wb3J0IGxpYgpwcmludChsaWIudmFyKQpvcGVuKCd0ZXN0LnR4dCcsICd3Jykud3JpdGUoJ3Rlc3QgMScpCmltcG9ydCBvcwpvcy5ta2RpcignZGlyJykKb3BlbignZGlyL3Rlc3QyLnR4dCcsICd3Jykud3JpdGUoJ3Rlc3QgMicpCg=="},
            {"path": "mod/__init__.py"},
            {"path": "mod/lib.py", "content": "dmFyID0gJ2hlbGxvJw=="},
        ],
    }));
    let expected = json!({
        "stdout": "hello\n",
        "returncode": 0,
        "files": [
            {"path": "dir/test2.txt", "size": 6, "content": "dGVzdCAy"},
            {"path": "test.txt", "size": 6, "content": "dGVzdCAx"},
        ],
    });
    assert_eq!(result, expected);
}

#[test]
#[ignore = "needs a running nsbox"]
fn failed_uploads_are_reported() {
    let result = eval(json!({
        "language": "python",
        "args": [""],
        "files": [{"path": "dir/test.txt"}, {"path": "dir"}],
    }));
    assert_eq!(result["returncode"], Value::Null);
    assert_eq!(
        result["stdout"],
        "IsADirectoryError: Failed to create file 'dir'."
    );
}

#[test]
#[ignore = "needs a running nsbox"]
fn endless_code_is_killed() {
    let result = python("while True: pass");
    assert_eq!(result["returncode"], 137);
    assert_eq!(result["stdout"], "");
}

#[test]
#[ignore = "needs a running nsbox"]
fn endless_output_is_stopped() {
    let result = python("while True: print('a' * 1000)");
    assert_eq!(result["returncode"], 143);
    assert!(result["stdout"].as_str().unwrap().len() <= 1_100_000);
}

#[test]
#[ignore = "needs a running nsbox"]
fn memory_is_limited() {
    let result = python("x = ' ' * 1_000_000_000");
    assert_eq!(result["returncode"], 1);
    assert!(result["stdout"].as_str().unwrap().contains("MemoryError"));
}

#[test]
#[ignore = "needs a running nsbox"]
fn network_and_system_files_are_blocked() {
    let result = python("import socket; socket.create_connection(('1.1.1.1', 80), 2)");
    assert_eq!(result["returncode"], 1);
    let result = python("open('/usr/lib/test', 'w')");
    assert!(
        result["stdout"]
            .as_str()
            .unwrap()
            .contains("Read-only file system")
    );
    let result = python("open('/etc/passwd')");
    assert!(result["stdout"].as_str().unwrap().contains("No such file"));
}

#[test]
#[ignore = "needs a running nsbox"]
fn crashes_and_bad_output_are_reported() {
    let result = python("import ctypes; ctypes.string_at(0)");
    assert_eq!(result["returncode"], 139);
    let result = python("import os; os.write(1, b'\\xff')");
    assert_eq!(result["returncode"], Value::Null);
    assert_eq!(
        result["stdout"],
        "UnicodeDecodeError: invalid Unicode in output pipe"
    );
    let result = python("\0");
    assert_eq!(result["stdout"], "ValueError: embedded null byte");
}

#[test]
#[ignore = "needs a running nsbox"]
fn deep_directories_are_rejected() {
    let result = python("import os\nx = ''\nfor _ in range(1000):\n    x += 'a/'\n    os.mkdir(x)");
    assert_eq!(result["returncode"], Value::Null);
    assert_eq!(
        result["stdout"],
        "FileParsingError: Exceeded directory depth limit while parsing attachments"
    );
}

#[test]
#[ignore = "needs a running nsbox"]
fn links_to_server_files_are_not_returned() {
    let result = python("import os; os.symlink('/etc/passwd', 'passwd')");
    assert_eq!(result["returncode"], 0);
    assert_eq!(result["files"], json!([]));
}

#[test]
#[ignore = "needs a running nsbox"]
fn requests_can_run_together() {
    let requests: Vec<_> = (0..6)
        .map(|_| thread::spawn(|| python("import time; ' ' * 33000000; time.sleep(0.1)")))
        .collect();
    for request in requests {
        assert_eq!(request.join().unwrap()["returncode"], 0);
    }
}
