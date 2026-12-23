# nsbox

Runs code you don't trust in a sandbox and returns the result over HTTP. The server is written in Rust, and [NsJail] does the isolation.

nsbox started as a fork of [snekbox], which is written in Python and only runs Python code.

Supports a memory [virtual read/write file system](#virtual-file-system) within the sandbox,
allowing text or binary files to be sent and returned.

A client sends code to a nsbox, the nsbox executes the code, and finally the results of the execution are returned to the client.

```mermaid
%%{init: { 'sequence': {'mirrorActors': false, 'messageFontWeight': 300, 'actorFontFamily': '-apple-system,BlinkMacSystemFont,Segoe UI,Helvetica,Arial,sans-serif' } } }%%
sequenceDiagram

actor Client
participant nsbox
participant NsJail
participant Code as Code Subprocess

Client ->>+ nsbox: HTTP POST
nsbox ->>+ NsJail: Runs code
NsJail ->>+ Code: Run code
Code -->>- NsJail: Execution result
NsJail -->>- nsbox: Execution result
nsbox -->>- Client: JSON response
```

The code is executed in a process that is launched through [NsJail], which is responsible for sandboxing the process.

The output returned by nsbox is truncated at around 1 MB by default, but this can be [configured](#environment-variables).

## Compared with the Python version

nsbox used to be a Python server built on Falcon and Gunicorn. Both versions use the same NsJail, two workers and the same test script. These numbers are from one GitHub Actions run each:

 | Python | Rust
--- | ------ | ----
First result after a restart | 326 ms | 34 ms
Memory after one run | 47.3 MiB | 1.6 MiB
Short Python programs per second, 8 clients | 64 | 88

The Rust version also doesn't follow symlinks when it returns files. The Python version did, so sandboxed code could read files from the server's container.

## HTTP REST API

Send a `POST` request to `/eval`. The server listens on `0.0.0.0:8060` by default.

```sh
curl http://localhost:8060/eval \
    -H 'Content-Type: application/json' \
    -d '{"language": "python", "input": "print(1 + 1)"}'
```

```json
{"files": [], "returncode": 0, "stdout": "2\n"}
```

Field | Description
----- | -----------
`language` | Required. One of the languages below.
`input` | The code to run.
`args` | Arguments for the language's runtime. `input` is added as the last one. Send `input`, `args` or both.
`files` | Files to create before running, as `{"path": "...", "content": "<base64>"}`.

`returncode` works like in a Unix shell. 137 usually means the time limit was reached, 143 means there was too much output, and 255 means NsJail failed. It is `null` when the code couldn't be run or its output couldn't be read, and `stdout` then says why.

Files the code creates or changes are returned in `files`. Symlinks, hidden files and names that start with `_` are left out.

### Supported languages

The `/eval` endpoint accepts a `language` field. Built-in language keys are:

`python`, `python3`, `py`, `nodejs`, `node`, `javascript`, `js`, `c`, `cpp`,
`c++`, `csharp`, `c#`, `cs`, `rust`, `rs`, `go`, `java`, `ruby`, `rb`, `php`,
`perl`, `lua`, `bash`, and `sh`.

For Python and Node.js, `input` is passed to the runtime using the standard
inline execution argument. For compiled languages such as C#, Rust, Go, Java,
C, and C++, nsbox writes the source into the sandbox memory filesystem,
compiles it inside the jail, and executes the result.

## Running nsbox

### Build the image
```
docker buildx build --no-cache -t nsbox .
```

### Run container
```
docker run --ipc=none --privileged -p 8060:8060 nsbox
```

To run it in the background, use the `-d` option. See the documentation on [`docker run`] for more information.

The above command will make the API accessible on the host via `http://localhost:8060/`. Currently, there's only one endpoint: `http://localhost:8060/eval`.

## Configuration

Configuration files can be edited directly. However, this requires rebuilding the image. Alternatively, a Docker volume or bind mounts can be used to override the configuration files at their default locations.

### NsJail

The main features of the default configuration are:

* Time limit
* Memory limit
* Process count limit
* No networking
* Restricted, read-only system filesystem
* Memory-based read-write filesystem mounted as working directory `/home`

NsJail is configured through the files in [`config`](config). They contain the exact values for the items listed above. The configuration format is defined by a [protobuf file][7] which can be referred to for documentation. The command-line options of NsJail can also serve as documentation since they closely follow the config file format.

### Memory File System

On each execution, the host will mount an instance-specific `tmpfs` drive, this is used as a limited read-write folder for the sandboxed code. There is no access to other files or directories on the host container beyond the other read-only mounted system folders. Instance file systems are isolated; it is not possible for sandboxed code to access another instance's writeable directory.

The sandboxed code execution will start with a writeable working directory of `home`. New files, and uploaded files with a newer last modified time, will be uploaded on completion.

### Environment Variables

Every variable is optional.

Name | Default | Description
---- | ------- | -----------
`nsbox_BIND` | `0.0.0.0:8060` | Address and port to listen on
`nsbox_WORKERS` | `2` | How many programs can run at once. Other requests wait in line.
`nsbox_MAX_OUTPUT_SIZE` | `1000000` | Most output to return, in bytes
`nsbox_MEMFS_SIZE` | `50331648` | Size of each run's file system, in bytes
`nsbox_FILES_LIMIT` | `100` | Most files to return
`nsbox_FILES_TIMEOUT` | `5` | Seconds allowed for reading files
`nsbox_FILES_PATTERN` | `**/[!_]*` | Which files to return
`nsbox_DEBUG` | | Turns on debug logs when set

## Third-party Packages

By default, the Python interpreter has no access to any packages besides the
standard library.

To expose third-party Python packages during evaluation, install them to a custom user site:

```sh
docker exec nsbox /bin/sh -c 'PYTHONUSERBASE=/nsbox/user_base pip install numpy'
```

In the above command, `nsbox` is the name of the running container. The name may be different and can be checked with `docker ps`.

The packages will be installed to the user site within `/nsbox/user_base`. To persist the installed packages, a volume for the directory can be created with Docker. For an example, see [`docker-compose.yml`].

If `pip`, `setuptools`, or `wheel` are dependencies or need to be exposed, then use the `--ignore-installed` option with pip. However, note that this will also re-install packages present in the custom user site, effectively making caching it futile. Current limitations of pip don't allow it to ignore packages extant outside the installation destination.

## Development

`cargo test` runs the unit and API tests. They don't need Docker or NsJail.

The tests in `tests/eval.rs` run real code in every language, so they need a running nsbox:

```sh
NSBOX_URL=http://localhost:8060 cargo test --test eval -- --ignored
```

GitHub Actions runs them for each push.

[snekbox]: https://github.com/python-discord/snekbox
[7]: https://github.com/google/nsjail/blob/master/config.proto
[`docker-compose.yml`]: docker-compose.yml
[`docker run`]: https://docs.docker.com/engine/reference/commandline/run/
[nsjail]: https://github.com/google/nsjail
