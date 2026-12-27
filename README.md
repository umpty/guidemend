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
guidemend merge first.xml second.xml.gz --output guide.xml
```

```
guide.xml      2 channels, 4 programmes
first.xml      2 programmes used
second.xml.gz  2 programmes used, 1 at a time that another guide has
```

The first guide counts. Where it has nothing for a channel, the next one fills the hole. `guide.xml` is replaced in one step, so a player that reads it at that moment sees the old or the new one. With a name that ends in `.gz` it is packed.

With `--list my.m3u` only the channels of your playlist stay. The addresses in it are never shown or kept.

### What is always repaired

A raw `&` or `<`, bytes that are not in the encoding of the file, characters and names that XML does not have, tags without an end, and parts in another order than the DTD asks for. The output counts what was repaired.

A programme that is not complete is left out, and the output says on which line it was. When a download broke off, everything before that is used. The exit code is 3 then.

Everything else stays: languages, credits, ratings, and elements that XMLTV does not know.

### Rules

Times and names only change when a rule says so. The rules are in a file for `--rules`:

```toml
add-stops = true
trim-overlaps = true

[[times]]
source = "first.xml"
channels = ["One.nl"]
zone = "Europe/Amsterdam"

[[times]]
source = "second.xml.gz"
shift = "-1h"

[[rename]]
source = "second.xml.gz"
channel = "one"
to = "One.nl"

[[playlist]]
entry = "One +1"
channel = "One.nl"
shift = "1h"
```

`guidemend help merge` describes each of them. A zone follows the change of the clock and a shift does not, so a guide in local time needs the zone.

## Development

```sh
make check
```

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE)
