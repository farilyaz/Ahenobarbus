# Contributing

Bug reports are very welcome, above all these two:

- **It held back something it should not have.** Say what the process was and how it was started.
- **It missed a job or an agent.** Say which one.

## Changing the code

```sh
cargo fmt && cargo clippy --all-targets && cargo test
```

The tests use made-up readings and `sleep` commands, so they are safe to run on a busy Mac.

Three rules hold everywhere, and a change that breaks one will not be merged:

1. Never kill a process.
2. Whatever the guard does is undone if the guard dies, even from `kill -9`.
3. The oldest job always keeps running at full speed.

New behaviour needs a test. Decisions live in `src/policy.rs`, which only looks at numbers, so most rules can be tested in a few lines.
