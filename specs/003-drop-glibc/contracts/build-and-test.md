# Contract: Program File, Build and Tests

The command line stays as in spec 001 ([cli.md](../../001-command-capture/contracts/cli.md)). This
contract covers what is new for people who pass on, build or test the tool.

## Program file

| Property | Guarantee |
|----------|-----------|
| Number of files | One per architecture, x86_64 and aarch64 |
| Needs from the system | A Linux kernel. No C library, no loader, no other library, no installation |
| Contents | The tool, SQLite 3.55.0 and musl 1.2.5 |
| Size for x86_64 | At most 4 MB |
| Test functions | None. `fault_injection` is not part of a release. |
| Store | The same format as before. Old and new versions can use one store at the same time. |

Variables for the loader, such as `LD_PRELOAD`, have no effect on the tool. The command inherits them.

## Building

### Required software

| System | Needed |
|--------|--------|
| Debian, Ubuntu | `rustup`, `gcc`, `musl-tools` |
| Alpine | `rustup`, `gcc`, `musl-dev` |

`rustup` installs the pinned version of Rust and the targets by itself. On Alpine, its package contains
only the installer, so `rustup-init` has to be run once.

### Commands

| Command | Result |
|---------|--------|
| `cargo build --release` | `target/x86_64-unknown-linux-musl/release/logrun` |
| `cargo install --path .` | The same program in Cargo's folder for programs |

On an ARM computer, set this first. The folder is then `target/aarch64-unknown-linux-musl/`:

```sh
export CARGO_BUILD_TARGET=aarch64-unknown-linux-musl
```

### Failures

| Problem | Result |
|---------|--------|
| C compiler for musl is missing | The build stops and names the program `x86_64-linux-musl-gcc`. |
| `CC` points to a compiler for glibc | The build stops while linking. |
| Program built for glibc on purpose | The build works, but the test `the_program_needs_no_libraries` fails, and so do two tests about signals that glibc reserves. |

## Testing

### Commands

The same on every system:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --features fault_injection
cargo test --release --test portability
cargo test --release --test performance -- --ignored --test-threads=1 --nocapture
```

The tests check the program without glibc, because that is the default target.

### Required programs

`bash`, `git`, `htop`, `less`, `man` with the page of `ls`, `more`, `nano`, `perl`, `prlimit`,
`python3`, `setsid`, `top`, `vi` and `vim`, besides the usual basic commands and the file `/etc/services`.

| System | Packages |
|--------|----------|
| Debian, Ubuntu | `bash git htop less man-db nano netbase perl procps python3 util-linux vim` |
| Alpine | `bash coreutils coreutils-doc git htop less man-db nano perl procps python3 util-linux vim` |

### Results

| Result | Meaning |
|--------|---------|
| `ok` | The test has checked what it describes. |
| `FAILED` with `not run: the program '<name>' is not installed` | Nothing was checked. Install the program. |
| `FAILED` with any other message | The tool or the test is wrong. |

No test passes without having checked anything.

### Alpine in a container

`tests/alpine/Containerfile` describes a suitable system. It needs `podman` or `docker` and works from
the project's folder. The commands are in the [quickstart](../quickstart.md#3-tests-on-alpine). They
must run as a normal user, without `--init`, with a shell as the first process and with 4 GiB for
`/dev/shm` ([research.md](../research.md), R11).
