#[cfg(target_os = "linux")]
mod linux {
    use std::{env, error::Error, num::NonZeroUsize, str::FromStr, sync::Arc, time::Duration};

    use nsbox::{
        api::{self, Job},
        languages,
        sandbox::{Sandbox, Settings},
    };
    use tokio::{
        net::TcpListener,
        signal::unix::{SignalKind, signal},
    };

    type Result<T> = std::result::Result<T, Box<dyn Error>>;

    const USAGE: &str = "Usage: nsbox [eval CODE [NSJAIL_ARGS ...] [--- RUN_ARGS ...]]";

    fn setting<T: FromStr<Err: Error + 'static>>(name: &str, default: &str) -> Result<T> {
        let name = format!("nsbox_{name}");
        let value = env::var(&name).unwrap_or_else(|_| default.into());
        value
            .parse()
            .map_err(|error| format!("{name}={value} is not valid: {error}").into())
    }

    fn sandbox() -> Result<(Sandbox, u64)> {
        let settings = Settings {
            max_output_size: setting("MAX_OUTPUT_SIZE", "1000000")?,
            memfs_size: setting("MEMFS_SIZE", "50331648")?,
            files_limit: setting("FILES_LIMIT", "100")?,
            files_timeout: Duration::from_secs(setting("FILES_TIMEOUT", "5")?),
            files_pattern: setting("FILES_PATTERN", "**/[!_]*")?,
        };
        let memfs_size = settings.memfs_size;
        Ok((Sandbox::new(settings)?, memfs_size))
    }

    fn eval(args: &[String]) -> Result<i32> {
        let [code, rest @ ..] = args else {
            return Err(USAGE.into());
        };
        let mut parts = rest.splitn(2, |arg| arg == "---");
        let nsjail_args = parts.next().unwrap_or_default();
        let mut run_args = parts
            .next()
            .map_or_else(|| vec!["-c".into()], <[_]>::to_vec);
        run_args.push(code.clone());

        let job = Job {
            language: languages::find("python").ok_or("Python is not configured")?,
            args: run_args,
            files: Vec::new(),
        };
        let result = sandbox()?.0.run(&job, nsjail_args)?;
        println!("{}", result.stdout);
        Ok(result.returncode.unwrap_or(1))
    }

    fn serve() -> Result<()> {
        let workers: NonZeroUsize = setting("WORKERS", "2")?;
        let bind: String = setting("BIND", "0.0.0.0:8060")?;
        let (sandbox, memfs_size) = sandbox()?;
        let runner: api::Runner = Arc::new(move |job| sandbox.run(&job, &[]));
        let max_body_size = memfs_size as usize / 3 * 4 + 1024 * 1024;
        let app = api::app(runner, workers.get(), max_body_size);

        tokio::runtime::Runtime::new()?.block_on(async {
            let mut terminate = signal(SignalKind::terminate())?;
            let mut interrupt = signal(SignalKind::interrupt())?;
            let listener = TcpListener::bind(&bind).await?;
            log::info!("Listening on {bind} with {workers} workers");
            axum::serve(listener, app)
                .with_graceful_shutdown(async move {
                    tokio::select! {
                        _ = terminate.recv() => {}
                        _ = interrupt.recv() => {}
                    }
                })
                .await?;
            Ok(())
        })
    }

    pub fn main() -> Result<()> {
        let debug = env::var("nsbox_DEBUG").is_ok_and(|value| !value.is_empty());
        let level = if debug {
            log::LevelFilter::Debug
        } else {
            log::LevelFilter::Info
        };
        env_logger::Builder::new().filter_level(level).init();

        let args: Vec<String> = env::args().skip(1).collect();
        match args.split_first() {
            None => serve(),
            Some((command, rest)) if command == "eval" => std::process::exit(eval(rest)?),
            Some(_) => Err(USAGE.into()),
        }
    }
}

#[cfg(target_os = "linux")]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    linux::main()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("nsbox only runs on Linux");
    std::process::exit(1);
}
