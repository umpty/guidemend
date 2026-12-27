<img src=".github/logo.svg" width="72" height="72" alt="">

# guidemend

Merges TV guides in XMLTV format and repairs their times and channel names.

Not released yet.

## Install and update

Linux and macOS:

```sh
curl -fsSL https://raw.githubusercontent.com/umpty/install/main/install.sh | sh -s -- guidemend
```

Windows:

```powershell
& ([scriptblock]::Create((irm https://raw.githubusercontent.com/umpty/install/main/install.ps1))) -Name guidemend
```

Run the same command again to update. With Homebrew: `brew install umpty/tap/guidemend` and `brew upgrade`.

## Usage

```sh
guidemend
```

## Development

```sh
make check
```

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE)
