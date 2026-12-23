use std::{
    collections::HashMap,
    fs::{self, Permissions},
    io::{self, Read},
    os::unix::{fs::PermissionsExt, process::ExitStatusExt},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    time::Duration,
};

use glob::Pattern;
use tempfile::{NamedTempFile, TempDir};

use crate::{
    api::{EvalResult, Job},
    config::JailConfig,
    files::{self, CollectError, FileAttachment, Limits},
    languages::CONFIGS,
    system,
};

const NSJAIL: &str = "/usr/sbin/nsjail";
const MEMFS_ROOT: &str = "/memfs";

#[derive(Debug, Clone)]
pub struct Settings {
    pub max_output_size: usize,
    pub memfs_size: u64,
    pub files_limit: usize,
    pub files_timeout: Duration,
    pub files_pattern: Pattern,
}

pub struct Sandbox {
    settings: Settings,
    jails: Vec<Jail>,
}

struct Jail {
    path: &'static str,
    config: JailConfig,
    args: Vec<String>,
}

struct MemFs {
    directory: TempDir,
}

impl MemFs {
    fn new(size: u64) -> io::Result<Self> {
        fs::create_dir_all(MEMFS_ROOT)?;
        let directory = tempfile::tempdir_in(MEMFS_ROOT)?;
        system::mount_tmpfs(directory.path(), size)?;
        let memfs = Self { directory };
        fs::create_dir(memfs.home())?;
        fs::set_permissions(memfs.home(), Permissions::from_mode(0o777))?;
        Ok(memfs)
    }

    fn home(&self) -> PathBuf {
        self.directory.path().join("home")
    }
}

impl Drop for MemFs {
    fn drop(&mut self) {
        if let Err(error) = system::unmount(self.directory.path()) {
            log::error!("Failed to unmount {:?}: {error}", self.directory.path());
        }
    }
}

impl Jail {
    fn load(path: &'static str) -> io::Result<Self> {
        let config = JailConfig::load(path)?;
        let cgroup_version = system::init_cgroups(&config)?;
        let mut args = Vec::new();
        if system::should_ignore_swap_limit(&config, cgroup_version)? {
            args.extend(
                ["--cgroup_mem_memsw_max", "0", "--cgroup_mem_swap_max", "-1"].map(String::from),
            );
        }
        if cgroup_version == 2 {
            args.push("--use_cgroupv2".into());
        }
        Ok(Self { path, config, args })
    }
}

impl Sandbox {
    pub fn new(settings: Settings) -> io::Result<Self> {
        let jails = CONFIGS
            .into_iter()
            .map(Jail::load)
            .collect::<Result<_, _>>()?;
        Ok(Self { settings, jails })
    }

    pub fn run(&self, job: &Job, nsjail_args: &[String]) -> io::Result<EvalResult> {
        let jail = self
            .jails
            .iter()
            .find(|jail| jail.path == job.language.config)
            .ok_or_else(|| io::Error::other("no NsJail config for this language"))?;
        let nsjail_log = NamedTempFile::new()?;
        let memfs = MemFs::new(self.settings.memfs_size)?;
        let home = memfs.home();

        let mut uploads = HashMap::new();
        for file in &job.files {
            match save_upload(file, &home) {
                Ok((path, modified)) => uploads.insert(path, modified),
                Err(error) => {
                    log::info!("Failed to create file {:?}: {error}", file.path);
                    let name = python_error_name(&error);
                    return Ok(failure(format!(
                        "{name}: Failed to create file '{}'.",
                        file.path
                    )));
                }
            };
        }

        let mut command = Command::new(NSJAIL);
        command
            .args(["--config", jail.path, "--log"])
            .arg(nsjail_log.path())
            .arg("--bindmount")
            .arg(format!("{}:home", home.display()))
            .args(&jail.args)
            .args(nsjail_args)
            .arg("--")
            .arg(&jail.config.exec_path)
            .args(&jail.config.exec_args)
            .args(job.args.iter().skip_while(|arg| arg.is_empty()));
        log::debug!("Running {command:?}");

        let (output, returncode) = match execute(command, self.settings.max_output_size) {
            Ok(result) => result,
            Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
                return Ok(failure("ValueError: embedded null byte"));
            }
            Err(error) => return Err(error),
        };
        let Ok(stdout) = String::from_utf8(output) else {
            return Ok(failure(
                "UnicodeDecodeError: invalid Unicode in output pipe",
            ));
        };
        let stdout = stdout.replace("\r\n", "\n").replace('\r', "\n");

        let limits = Limits {
            count: self.settings.files_limit,
            total_size: self.settings.memfs_size,
            timeout: self.settings.files_timeout,
            pattern: &self.settings.files_pattern,
        };
        let files = match files::collect(&home, &uploads, &limits) {
            Ok(files) => files,
            Err(error) => {
                log::info!("Failed to read output files: {error:?}");
                return Ok(failure(match error {
                    CollectError::Depth => {
                        "FileParsingError: Exceeded directory depth limit while parsing attachments"
                    }
                    CollectError::Timeout => {
                        "TimeoutError: Exceeded time limit while parsing attachments"
                    }
                    CollectError::Io(_) => {
                        "FileParsingError: Unknown error while parsing attachments"
                    }
                }));
            }
        };

        let nsjail_log = fs::read(nsjail_log.path())?;
        let nsjail_log = String::from_utf8_lossy(&nsjail_log);
        if nsjail_log.is_empty() && returncode == 255 {
            write_log(&stdout);
        } else {
            write_log(&nsjail_log);
        }
        log::info!("nsjail return code: {returncode}");

        Ok(EvalResult {
            stdout,
            returncode: Some(returncode),
            files,
        })
    }
}

fn failure(message: impl Into<String>) -> EvalResult {
    EvalResult {
        stdout: message.into(),
        ..Default::default()
    }
}

fn save_upload(file: &FileAttachment, home: &Path) -> io::Result<(PathBuf, std::time::SystemTime)> {
    let path = file.save_to(home)?;
    fs::set_permissions(&path, Permissions::from_mode(0o777))?;
    let modified = fs::metadata(&path)?.modified()?;
    Ok((path, modified))
}

fn python_error_name(error: &io::Error) -> &'static str {
    match error.kind() {
        io::ErrorKind::IsADirectory => "IsADirectoryError",
        io::ErrorKind::NotADirectory => "NotADirectoryError",
        io::ErrorKind::AlreadyExists => "FileExistsError",
        io::ErrorKind::NotFound => "FileNotFoundError",
        io::ErrorKind::PermissionDenied => "PermissionError",
        _ => "OSError",
    }
}

fn execute(mut command: Command, max_output: usize) -> io::Result<(Vec<u8>, i32)> {
    let (mut reader, writer) = io::pipe()?;
    command
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer);
    let mut child = command.spawn()?;
    drop(command);

    let mut output = Vec::new();
    let read = reader
        .by_ref()
        .take(max_output as u64 + 1)
        .read_to_end(&mut output);
    if read.is_err() || output.len() > max_output {
        log::info!("Stopping NsJail because its output is over the limit or unreadable.");
        system::terminate(child.id())?;
        output.truncate(max_output);
        trim_partial_character(&mut output);
    }
    drop(reader);

    let status = child.wait()?;
    read?;
    let returncode = status
        .code()
        .unwrap_or_else(|| 128 + status.signal().unwrap_or_default());
    Ok((output, returncode))
}

fn trim_partial_character(output: &mut Vec<u8>) {
    if let Err(error) = std::str::from_utf8(output)
        && error.error_len().is_none()
    {
        output.truncate(error.valid_up_to());
    }
}

fn write_log(text: &str) {
    for line in text.lines() {
        let level = line.strip_prefix('[').and_then(|rest| rest.chars().next());
        let message = line.splitn(3, ']').nth(2).unwrap_or(line).trim_start();
        match level {
            Some('D') => log::debug!("{message}"),
            Some('I') if message.starts_with("pid=") => log::info!("{message}"),
            Some('I') => log::debug!("{message}"),
            Some('W') => log::warn!("{message}"),
            Some('E' | 'F') => log::error!("{message}"),
            _ => log::warn!("Failed to parse log line '{line}'"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shell(script: &str, max_output: usize) -> (Vec<u8>, i32) {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        execute(command, max_output).unwrap()
    }

    #[test]
    fn stdout_and_stderr_are_combined() {
        let (output, code) = shell("echo out; echo err >&2; exit 3", 100);
        assert_eq!(output, b"out\nerr\n");
        assert_eq!(code, 3);
    }

    #[test]
    fn too_much_output_stops_the_process() {
        let (output, code) = shell("exec yes", 1001);
        assert_eq!(output.len(), 1001);
        assert!(code > 128);
    }

    #[test]
    fn signals_become_shell_return_codes() {
        assert_eq!(shell("kill -9 $$", 100).1, 137);
    }

    #[test]
    fn null_bytes_are_invalid_input() {
        let mut command = Command::new("sh");
        command.arg("a\0b");
        let error = execute(command, 100).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn cut_characters_are_trimmed() {
        let mut output = "aé".as_bytes()[..2].to_vec();
        trim_partial_character(&mut output);
        assert_eq!(output, b"a");
    }
}
