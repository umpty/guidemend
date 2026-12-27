# Brief

| Field | Value |
|---|---|
| Size | tool |
| Blueprint | [cli.md](https://github.com/umpty/handbook/blob/main/blueprints/cli.md) |
| Stack | rust |
| Owner | ssl |

## Problem

A TV guide for a player is an XMLTV file, usually made from several sources. They disagree. One gives its times without a zone, or calls local time UTC, so everything is an hour off, and two hours after the clock changes. One calls a channel `One.nl` and the next one `one`. One has a hole where another is complete. Downloads break off, and files hold a raw `&` or are in another encoding than they say, after which a strict reader refuses all of it. Finding out which programme is off by how much is an evening of comparing lists.

## Users

People who run their own player or media server with a playlist and one or more guides. They are at home in a terminal and know what an M3U and an XMLTV file are. They run the tool from a timer, right after the download.

## Prior art

Used in a container on the same files: a good guide, the same one with local times without a zone, one with a hole of six hours, one an hour off, and guides with a raw `&`, Windows-1252, an unknown element, parts in another order, and a download that broke off. The guides cover the change of the clock in October.

| Tool | Used or read | Gets right | Gets wrong | We take |
|---|---|---|---|---|
| XMLTV tools 1.4.0 (`tv_sort`, `tv_merge`, `tv_augment_tz`, `tv_cat`, `tv_validate_file`), Perl | Used | The reference for the format. Adds ends that are missing. Output that is valid by the DTD | Refuse the whole file at a raw `&`, a wrong byte or a missing end. Drop unknown elements without a word, and `desc` and `credits` when they are in another order, with exit code 0. `tv_merge` replaces the good guide by the one that is an hour off. `tv_augment_tz` takes one zone for the whole file and reads the second 02:20 of the night in October wrong. 25 s and 678 MB for a guide of 190 MB | The order of elements, the ends |
| fhs-xmltv-tools 0.1.16, Python | Used | Joins and filters, has a file with tasks | Puts two guides after each other, so every programme is there twice. Refuses a raw `&`, a wrong byte, an unknown element and a missing end. Changes `+0000` into another offset as text, which is wrong after the change of the clock | |
| Dispatcharr 0.35.1 | Read | Matches guides with a playlist | A server with a database. An offset per guide is asked for and not there | Matching by name |

## What makes this one worth using

1. It says which guide is off, by how much and for which channels, with the number of programmes that prove it, before anything changes. No tool above looks for that.
2. It keeps what it does not know and says what it had to leave out. A guide with one bad byte is a guide without one programme, not without all of them.

## Stack

Rust: guides are hundreds of megabytes of untrusted input, and the tool ships as one binary to people without a toolchain ([stack.md](https://github.com/umpty/handbook/blob/main/stack.md), step 3).

## Scope

- `guidemend check` says what is wrong in guides, between guides and between a guide and a playlist.
- `guidemend propose` writes that as a file with rules.
- `guidemend merge` makes one guide of several, with the channels of a playlist and the rules of a file.

## Non goals

- Downloading guides, or descriptions and pictures from elsewhere.
- A server, a player, or changes to a playlist.
- Translating categories.

## Updates

One command installs and updates it, with the umpty installer or Homebrew. Nothing is stored between runs. The rules file is read strictly: a word in it that is not known is refused, because a rule that is skipped in silence gives wrong times.

## Budgets

| Budget | Target | Measured by |
|---|---|---|
| Start, 99th percentile of 200 runs of `--version` | under 50 ms | `cargo bench` |
| Memory of `merge` on 200 MB, 500 channels and 14 days | under 100 MB | `cargo bench` |
| Memory of `check` on two of those | under 150 MB | `cargo bench` |
| Time of `merge` on one of those | under 10 s | `cargo bench` |

## Entry points

| Input | Defended against |
|---|---|
| Arguments | Parsed into types before anything is read |
| Guides | Read as a stream. Of titles at most 64 MiB is kept for the comparison. No entity is resolved and nothing outside the file is opened. Limits: 2 GB unpacked per file unless `--max-size` says otherwise, 16 MiB for one element, 64 levels of nesting, 5 million programmes, 200,000 channels |
| Playlists | The addresses are never kept. A line of more than 1 MiB is refused |
| Rules | Unknown words, two rules about the same thing and impossible values are refused with their line |
| Names in any of these, in the output | Characters that cannot be seen are written out, addresses are cut after the host, and values named like a password are hidden. A rule has to hold the identifier of a channel as it is, also when that is an address with a password |
| The output file | Written next to the old one and renamed over it when all of it is on the disk. A link stays a link, and the permissions stay |

## Choices

- **A difference between two guides is only certain with titles.** Start times alone fall together by chance on every full hour, so they give a hint and no rule. The numbers (10 programmes, 8 of 10 together, half of the titles, no other difference half as good) are tested with pairs of good guides that have other programmes. A channel that only has the same name in both guides can be another feed of the same programmes, as channels that repeat a block of films all day are. There a difference counts when most channels of the two guides show it.
- **Two guides only agree when no other time fits as well.** A channel that shows most programmes twice in a row still fits by half when it is an hour off. The best other time is always looked for, and one that is clearly better, by one programme in twenty, takes away the agreement.
- **Only a finding with a remedy gives exit code 1.** Each has a rule that settles it, so `check --rules` is silent until something new goes wrong. Holes, missing ends and entries without a guide are normal, and are only told.
- **An entry of the playlist is certain only by the same name.** Spaces, dashes and words such as HD do not count. Numbers, `+1` and regions do, and UHD is asked about, because such a channel often has programmes of its own.
- **Its own reader for XML.** A parser that follows the rules has to stop at the first fault, and the faults are the reason for this tool. Reading goes on at the next tag instead. The tests compare what it writes with an ordinary parser.
- **Nothing in times and names changes without a rule.** What is always repaired is what no reader could read, and it means the same afterwards.
- **A programme of a later guide is used whole or not at all.** Cutting one to the size of a hole would invent a time.
- **The text of the programmes goes to a file without a name next to the output**, because a guide has to fit in memory of a small computer.
- **A guide that cannot be read at all ends the run.** The old output stays, instead of one from which half the channels are gone.
- **A clock that shows a time twice** is read in the order of the guide. When that does not tell, it is the first of the two, and the output counts it.

## Deviations

- An unknown word in the rules file is an error, not a warning, for the reason under Updates.

## Done

- A guide merged with nothing has the same content, compared as trees by another parser, on real guides too.
- Zones agree with `zdump` on the nights that the clock changes.
- The files that the tools above refuse or damage come out whole.
- Every option, exit code and JSON field is documented and tested.
