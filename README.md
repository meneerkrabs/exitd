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
| `--start-after-ms` | immediate | 86400000 | Interruptible wait before the first launch, lock held |
| `--heartbeat-ms` | off | 86400000 | Maximum silence between local pulses |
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
after a crash. States: scheduled (attempt 0), running, unhealthy, backoff, success, failed, spawn_error, timeout,
stopped. Arguments and environment are not written into the snapshot.

Use trusted UTF-8 commands. No implicit shell; the worker inherits environment,
stdout and stderr, with null stdin. This is not a sandbox. Use same-user workers
that stay in their process group. Detached descendants, supervisor SIGKILL and
uninterruptible kernel waits are outside cleanup and deadline guarantees.
There is no hot reload or concurrent job queue.

## Health and scheduling

With `--heartbeat-ms`, a long-running worker must create `.exitd.beat` in the
job directory regularly (for example `: > .exitd.beat` after each batch).
The supervisor unlinks any stale pulse before each launch, then consumes pulses
by unlinking the file on the monitor tick. Leave ample margin above 10 ms for
polling and OS scheduling. Multiple pulses can coalesce. A worker may finish
before the first pulse. Missing the deadline triggers the same group shutdown
and retry budget as timeout, with outcome `unhealthy`. Pulses never extend the
absolute runtime limit. Filesystem errors other than absence are supervisor
errors. Without this option the file is untouched.

For an in-process queue, `exitd::next_ready(&jobs, rank)` selects one eligible
job. Return `None` to skip it or `Some((priority, id))` to rank it. Lowest
priority number wins, then lexicographically lowest ID, then input order.
The caller owns the queue and clock. For offline source vendoring, copy
`src/lib.rs` as a module alongside `LICENSE`; it needs only `std`.

## Development

`cargo fetch --locked` once, then `cargo test --frozen` and
`cargo clippy --frozen --all-targets -- -D warnings`. Tests use temporary
folders, local shell workers and real signals. CI checks every resolved crate's
license. MIT; the only external crate is `libc` (MIT OR Apache-2.0).

## Package

`ci/package.sh` runs the tests, packages `exitd-0.1.0.crate` with
`cargo package --locked`, builds the release binary and writes both with
`toolchain.txt` and `SHA256SUMS` into `OUT`. Run it from a clean checkout of one
commit; Cargo stamps the crate with a fixed mtime, so the digest depends only on
the commit and the Cargo version. `ci/verify-package.sh` fails closed unless the
crate holds only `src/`, `tests/`, `README.md`, `LICENSE`, the manifest and the
lockfile, matches the checkout byte for byte, records the HEAD commit in
`.cargo_vcs_info.json`, packages again to the same digest and the binary answers
`--help`. The `Verified packages` workflow runs both on `main`, publishes the
files as `packages-<commit>` and attests build provenance. Install from the
crate with `cargo install --locked exitd-0.1.0.crate`.