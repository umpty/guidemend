# Contributing

This project follows the [umpty handbook](https://github.com/umpty/handbook). Read `process.md` there before the first change.

```sh
make check
```

runs the lint, tests and audit of CI. `make fmt` formats. A change is ready when `make check` passes.

## Requirements

- Rust through [rustup](https://rustup.rs); the toolchain is pinned in `rust-toolchain.toml`
- make
- `make setup` installs the remaining tools

## Proof

`cargo bench` measures the budgets in `docs/brief.md`. The workflow `proof` does that on a worker too, and fuzzes the readers for twenty minutes each. With a nightly toolchain and `cargo-fuzz` the same runs on your own machine: `cargo +nightly fuzz run guide fuzz/corpus/guide fuzz/seeds/guide -- -dict=fuzz/words`, after `mkdir -p fuzz/corpus/guide`. What it proves is in `fuzz/fuzz_targets`: whatever comes in, a strict parser reads what goes out, and merging that again changes nothing.

## Deviations

- An unknown word in the rules file is an error, where the handbook asks for a warning about unknown settings. A rule that is skipped gives a guide with wrong times, and nobody reads a warning in the log of a timer.
- XML is read by code of this project, in `src/xml.rs`, where the handbook asks to import a parser. One that follows the rules has to stop at the first fault, and going on after a fault is what this tool is for.
