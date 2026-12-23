use std::{
    env, fs, io,
    process::{Command, ExitStatus, exit},
};

const WORKDIR: &str = "/home";

struct Toolchain {
    source: &'static str,
    compile: &'static [&'static str],
    run: &'static [&'static str],
}

fn toolchain(language: &str) -> Option<Toolchain> {
    let (source, compile, run): (_, &[&str], &[&str]) = match language {
        "c" => (
            "main.c",
            &["gcc", "main.c", "-O2", "-o", "main"],
            &["./main"],
        ),
        "cpp" => (
            "main.cpp",
            &["g++", "main.cpp", "-O2", "-o", "main"],
            &["./main"],
        ),
        "csharp" => (
            "Program.cs",
            &["mcs", "-out:Program.exe", "Program.cs"],
            &["mono", "Program.exe"],
        ),
        "rust" => (
            "main.rs",
            &["rustc", "main.rs", "-O", "-o", "main"],
            &["./main"],
        ),
        "go" => (
            "main.go",
            &["go", "build", "-o", "main", "main.go"],
            &["./main"],
        ),
        "java" => (
            "Main.java",
            &[
                "javac",
                "-J-Xmx256m",
                "-J-XX:+UseSerialGC",
                "-J-XX:TieredStopAtLevel=1",
                "-J-XX:CompressedClassSpaceSize=64m",
                "-J-XX:-UsePerfData",
                "Main.java",
            ],
            &[
                "java",
                "-Xmx256m",
                "-XX:+UseSerialGC",
                "-XX:CompressedClassSpaceSize=64m",
                "-XX:-UsePerfData",
                "-Djava.io.tmpdir=/home",
                "Main",
            ],
        ),
        "ruby" => ("main.rb", &[], &["ruby", "main.rb"]),
        "php" => ("main.php", &[], &["php", "main.php"]),
        "perl" => ("main.pl", &[], &["perl", "main.pl"]),
        "lua" => ("main.lua", &[], &["lua", "main.lua"]),
        "bash" => ("main.sh", &[], &["bash", "main.sh"]),
        _ => return None,
    };
    Some(Toolchain {
        source,
        compile,
        run,
    })
}

#[cfg(unix)]
fn exit_code(status: ExitStatus) -> i32 {
    use std::os::unix::process::ExitStatusExt;
    status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or_default())
}

#[cfg(not(unix))]
fn exit_code(status: ExitStatus) -> i32 {
    status.code().unwrap_or(1)
}

fn run(command: &[&str], args: &[String]) -> i32 {
    match Command::new(command[0])
        .args(&command[1..])
        .args(args)
        .status()
    {
        Ok(status) => exit_code(status),
        Err(error) => {
            eprintln!("{}: {error}", command[0]);
            127
        }
    }
}

fn main() -> io::Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    let [language, program_args @ .., source] = args.as_slice() else {
        eprintln!("Usage: language_runner LANGUAGE [PROGRAM_ARGS ...] SOURCE");
        exit(64);
    };
    let Some(toolchain) = toolchain(language) else {
        eprintln!("Unsupported language: {language}");
        exit(64);
    };

    env::set_current_dir(WORKDIR)?;
    fs::write(toolchain.source, source)?;
    if language == "go" {
        fs::create_dir_all(env::var("GOTMPDIR").unwrap_or_else(|_| ".cache/go-tmp".into()))?;
    }
    if !toolchain.compile.is_empty() {
        let code = run(toolchain.compile, &[]);
        if code != 0 {
            exit(code);
        }
    }
    exit(run(toolchain.run, program_args));
}
