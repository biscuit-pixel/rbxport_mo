<p align="center">
  <img src="docs/mo/mo-icon.svg" alt="" width="128">
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/mo/rbxport-mo-wordmark-light.svg">
    <img src="docs/mo/rbxport-mo-wordmark.svg" alt="rbxport_mø" width="440">
  </picture>
</p>

<p align="center">
  <b>The møušn edition of <a href="https://github.com/chrisle/rbxport">rbxport</a>.</b><br>
  rbxport's library, USB export and PRO DJ LINK, plus a set planner, drop cues and a darker coat of paint.
</p>

<p align="center">
  <a href="https://github.com/biscuit-pixel/rbxport_mo/releases"><b>Download</b></a> ·
  <a href="#whats-new-here">What's new</a> ·
  <a href="#credits">Credits</a> ·
  <a href="#licence-and-legal">Licence</a>
</p>

> [!NOTE]
> **rbxport_mø is an unofficial fork of [rbxport](https://github.com/chrisle/rbxport) by Chris Le (TRIODE).**
> Nearly everything in here is his work. It is not made, endorsed or supported by him, so report
> problems with this edition [here](https://github.com/biscuit-pixel/rbxport_mo/issues), not upstream.
> If you like it, [support the original](https://www.paypal.com/donate/?hosted_button_id=H6GGU8PHP8CJE).

![The set planner: three decks of a mix laid out on a timeline, with crossfades](docs/mo/screenshots/planner.png)

## What's new here

Everything rbxport does, plus:

- **Set planner.** Lay tracks out on up to four decks, overlap them, draw fades and EQ moves, and
  hear the mix before you play it. Render it to WAV or MP3, or export it as a playlist with the
  mix points written as cues.
- **Mute and solo per deck**, right under the deck name. Ctrl-click solo to hear one deck alone.
- **Playback that keeps up.** Decks are mixed in parallel and resampled once for your sound card,
  so several tracks play without stutter, even on a 192 kHz interface.
- **Drop cues.** Analysis can find the drops and mark them with hot cues and memory cues.
- **ZIP import.** Import a ZIP of tracks as a playlist, in one step.
- **The møušn look.** Dark chassis, dotted type, one red slash. Dark scrollbars included.
- **Its own identity.** It installs beside the official rbxport and doesn't touch it. It doesn't
  update itself; new versions land on [Releases](https://github.com/biscuit-pixel/rbxport_mo/releases).

Based on rbxport 1.11.0. The full list of changes, with dates, is the
[git history](https://github.com/biscuit-pixel/rbxport_mo/commits/_mo).

| | |
| --- | --- |
| ![The library, as in rbxport](docs/mo/screenshots/library.png) | ![Drop cue settings in Analysis](docs/mo/screenshots/analysis.png) |
| The library, as in rbxport. | Drop cues, in Preferences › Analysis. |

![About rbxport_mø](docs/mo/screenshots/about.png)

<sub>Screenshots use the app's built-in demo library.</sub>

## Install

Grab the latest from [Releases](https://github.com/biscuit-pixel/rbxport_mo/releases).

**Windows.** Run `rbxport-mo_…_x64-setup.exe`. The installer isn't signed, so SmartScreen may say
it protected your PC: click **More info → Run anyway**.

**macOS.** Open the `.dmg` and drag **rbxport-mo** to Applications. It isn't notarised, so the
first time, right-click the app → **Open → Open**. If macOS still says it's damaged:

```sh
xattr -dr com.apple.quarantine "/Applications/rbxport-mo.app"
```

**Before anything writes to your library:** close rekordbox and back the library up. rbxport_mø
works on the same rekordbox library and USB sticks as rbxport, with the same care, but it's your
music: keep a backup.

## Build it yourself

Same toolchain as rbxport (Rust, Node 22, pnpm); see its
[getting started guide](docs/development/getting-started.md).

```sh
pnpm install
pnpm tauri dev      # run it
pnpm tauri build    # make an installer
```

Releases are built by GitHub Actions: **Actions → møušn release → Run workflow** builds the
Windows and macOS installers into a draft release. The graphics are drawn from the fonts by
[`scripts/brand/make_brand.py`](scripts/brand/make_brand.py).

## Credits

- **[rbxport](https://github.com/chrisle/rbxport)** by **Chris Le / [TRIODE](https://triodeofficial.com)**
  and its contributors: the app this is built on, nearly all of it. Its original README is kept in
  [docs/UPSTREAM_README.md](docs/UPSTREAM_README.md).
  [Support rbxport](https://www.paypal.com/donate/?hosted_button_id=H6GGU8PHP8CJE).
- **[Rubber Band Library](https://breakfastquay.com/rubberband/)** by Particular Programs Ltd.:
  time-stretching and pitch-shifting (GPL).
- **Fonts:** [Bitcount Prop Single](https://fonts.google.com/specimen/Bitcount+Prop+Single),
  [Bricolage Grotesque](https://fonts.google.com/specimen/Bricolage+Grotesque) and
  [Martian Mono](https://fonts.google.com/specimen/Martian+Mono), under the SIL Open Font
  License 1.1 (in [public/fonts](public/fonts)).
- **This edition** (the set planner, drop cues, ZIP import, playback changes, design, icon and
  graphics) by **møušn**.

## Licence and legal

rbxport_mø is free software: you can redistribute it and/or modify it under the terms of the
**GNU General Public License, version 2 or (at your option) any later version**, as published by
the Free Software Foundation. See [LICENSE](LICENSE) and [LICENSING.md](LICENSING.md).

- **Copyright.** rbxport © Chris Le and contributors. Changes in this edition © møušn, under the
  same licence.
- **Changes.** This is a modified version of rbxport. Every change is recorded, with its date, in
  this repository's git history, on the [`_mo`](https://github.com/biscuit-pixel/rbxport_mo/tree/_mo) branch.
- **Source.** The complete corresponding source of every release is in this repository, at the
  tag the release was built from.
- **No warranty.** It is distributed in the hope that it will be useful, but WITHOUT ANY WARRANTY;
  without even the implied warranty of MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
  GNU General Public License for details.
- **No endorsement.** rbxport_mø is not affiliated with, endorsed by or sponsored by Chris Le /
  TRIODE, AlphaTheta Corporation or Pioneer DJ. The name rbxport is used only to say what this is
  based on. rekordbox, CDJ, XDJ and PRO DJ LINK are trademarks of their respective owners.
- **Forks of this fork** are welcome under the same licence. Please give yours its own name and
  look, so nobody mistakes it for this edition or for rbxport.

<p align="center"><br>
  <a href="https://github.com/biscuit-pixel"><img src="docs/mo/mousn.svg" alt="made by møušn" height="44"></a>
</p>
