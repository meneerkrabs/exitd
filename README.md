# exitd

Run a foreground job with a deadline and a finite retry budget on Linux or macOS.
One working directory represents one job. No daemon or remote control plane.

```sh
cargo install --locked --path .  # Rust 1.89+; put ~/.cargo/bin on PATH
mkdir demo && cd demo
# Synthetic worker: fail once, then finish successfully.
exitd run --attempts 2 --delay-ms 500 -- /bin/sh -c 'test -f ready || { touch ready; exit 1; }'
exitd status
```

Use `exitd run -- sleep 60` to watch a running job with `exitd status` from
another terminal in the same directory. Press Ctrl-C to stop it.

## Policy

Pass each option once before `--`. Values are positive integers.

| Option | Default | Maximum | Meaning |
|---|---:|---:|---|
| `--attempts` | 3 | 100 | Total launches including the first |
| `--timeout-ms` | 300000 | 86400000 | Per-attempt runtime after spawn |
| `--grace-ms` | 2000 | 60000 | Wait after TERM for the leader to exit |
| `--delay-ms` | 250 | 86400000 | Initial retry delay, at most the cap |
| `--cap-ms` | 10000 | 86400000 | Ceiling for doubled retry delays |

Exit zero ends supervision. Spawn failure, nonzero exit, signal death or timeout
consumes an attempt. Exit codes: 0 success, 1 exhausted, 2 usage or supervisor
error, 130 interrupted, 143 terminated. SIGINT and SIGTERM interrupt backoff;
the handler only records the first signal. The monitor polls every 10 ms,
sends TERM to the worker process group on timeout or shutdown, then KILL to
remaining group members when the leader exits or grace expires. It waits for
the direct child before retrying. Normal completion also clears the group.

## Local state and limits

Use a trusted, writable local directory. Reserve `.exitd.lock` (advisory lock;
do not unlink), `.exitd.next` (temporary) and `.exitd.status` (atomic snapshot).
`status` prints the last snapshot, not a liveness guarantee: it can be stale
after a crash. States: running, backoff, success, failed, spawn_error, timeout,
stopped. Arguments and environment are not written into the snapshot.

Use trusted UTF-8 commands. No implicit shell; the worker inherits environment,
stdout and stderr, with null stdin. This is not a sandbox. Use same-user workers
that stay in their process group. Detached descendants, supervisor SIGKILL and
uninterruptible kernel waits are outside cleanup and deadline guarantees.
There is no hot reload, multi-worker scheduling or application health probe.

## Development

`cargo fetch --locked` once, then `cargo test --frozen` and
`cargo clippy --frozen --all-targets -- -D warnings`. Tests use temporary
folders, local shell workers and real signals. CI checks every resolved crate's
license. MIT; the only external crate is `libc` (MIT OR Apache-2.0).
