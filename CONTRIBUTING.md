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

## Deviations

- An unknown word in the rules file is an error, where the handbook asks for a warning about unknown settings. A rule that is skipped gives a guide with wrong times, and nobody reads a warning in the log of a timer.
- XML is read by code of this project, in `src/xml.rs`, where the handbook asks to import a parser. One that follows the rules has to stop at the first fault, and going on after a fault is what this tool is for.
