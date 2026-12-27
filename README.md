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

`first.xml` is a guide whose channels are an hour off, and `second.xml` is another one for the same channels:

```sh
guidemend check second.xml first.xml --list my.m3u --zone Europe/Paris
```

```
second.xml  2 channels, 56 programmes, 2026-12-25 to 2026-12-25
first.xml   2 channels, 56 programmes, 2026-12-25 to 2026-12-25
times       2 channels: first.xml has the clock of Europe/Paris, and read that way it agrees with second.xml: One.fr 28 of 28 programmes, Two.fr 28 of 28 programmes
names       Two.fr in first.xml is two
            "ONE FHD" is One.fr

times   2 channels in first.xml state no zone, which means UTC: One.fr, Two.fr
        2 of 3 channels could be compared
names   "One +1" is perhaps One.fr, 1h later
my.m3u  0 of 3 entries have a guide
        no guide for "Radio"
```

Nothing is changed. What comes first is certainly wrong and gives exit code 1. What comes after the empty line is only useful to know.

`propose` writes the rules that repair it, and `merge` makes one guide of all of them:

```sh
guidemend propose second.xml first.xml --list my.m3u --zone Europe/Paris > fix.toml
guidemend merge second.xml first.xml --list my.m3u --rules fix.toml --output guide.xml
```

A rule that is certain is switched on. One that is not, such as that for `One +1`, is there behind a `#` with the reason. Read the file once, and use it again for every new download. `check` with the same `--rules` then only reports what is new, and `propose --rules fix.toml` writes only the rules that are not in the file yet: add them to it.

### When a guide counts as wrong

For every channel that two guides have, the start times and the titles are compared. A difference counts when at least 10 programmes can be compared, 8 of 10 start together once it is taken away, half of those have the same title, and no other difference fits even half as well. A channel that repeats itself can agree at more than one time. It is then reported as that, and never as right. When another time fits clearly better than the one in the guide, the output says so as a doubt, with exit code 0.

Channels support each other. When at least three are off by the same, and no more than half as many are off by something else, that also settles the doubts about the others.

Which of two guides is wrong cannot be seen from that. A guide that states no zone while the other one does is the suspect. Otherwise the rule stays behind its `#` until you name the right one with `--trust second.xml`.

Local time is recognized by the zone of `--zone`, or of this machine. A zone follows the change of the clock and a shift of an hour does not, so the zone is the better rule.

### How guides are merged

The first guide counts. Where it has nothing for a channel, the next one fills the hole. With `--list` only the channels of your playlist stay, under the `tvg-id` or name that they have there. The addresses in the playlist are never shown or kept.

`guide.xml` is replaced in one step, so a player that reads it at that moment sees the old or the new one. With a name that ends in `.gz` it is packed. When no programme is left, nothing is written and the old guide stays.

Times and names only change when a rule says so. This is always repaired: a raw `&` or `<`, bytes that are not in the encoding of the file, characters and names that XML does not have, tags without an end, and parts in another order than the DTD of XMLTV asks for. Everything else in a channel or programme stays, also elements that XMLTV does not know. Comments between the programmes do not, and the output counts the programmes that stand in a comment.

A programme that is not complete is left out, and the output names the line. When a download broke off, everything before that is used. The exit code is 3 then, so a script can tell. It is 3 too when a guide has no programme at all, because the next one then fills everything. A `<!--` or `<![CDATA[` without an end does not hide the programmes behind it.

## Rules

```toml
add-stops = true
trim-overlaps = true

[[times]]
source = "first.xml"
channels = ["One.fr", "Two.fr"]
zone = "Europe/Paris"

[[times]]
source = "second.xml"
channels = ["Three.fr"]
shift = "-1h"

[[rename]]
source = "first.xml"
channel = "Two.fr"
to = "two"

[[prefer]]
source = "first.xml"
channels = ["One.fr"]

[[playlist]]
entry = "One +1"
channel = "One.fr"
shift = "1h"
```

`guidemend help merge` describes each of them. A word that is not known is refused, because a rule that is skipped in silence gives wrong times. The rules hold the identifiers of channels as they are: `propose` marks one that is an address or has a password, so look for that before you share the file.

## Speed

A guide of 225 MB with 500 channels and 14 days is merged in about 2 s with 27 MB of memory. Comparing two of them takes 1.6 to 3.1 s and 55 MB. Both are medians of five runs of `cargo bench` on Linux workers of GitHub, which differ that much from one to the next.

## Limits

- It downloads nothing. A timer with `curl` in front of it does.
- It does not know which programme is really on. When two guides have the same fault, they agree.
- An XML reader with namespaces can refuse a guide that uses a prefix without declaring it. That is not repaired.

## Development

```sh
make check
```

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE)
