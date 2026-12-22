# La Belle Lucie

La Belle Lucie for the Linux desktop, with a modern, flat look. In Scandinavia
the game is known as vifte (fan) patience, and in English also as Fair Lucy or
Midnight Oil. It is a single native executable written in Rust, with the fonts
and artwork built in.

![A game in progress on the plum table](docs/screenshot.png)

## How to play

All 52 cards are dealt face up in fans of three, with one card left over for a
fan of its own. The aim is to build each suit up from ace to king on the four
foundations.

- Only the top card of a fan can move. It goes onto the next higher card of the
  same suit, or home to its foundation.
- An empty fan stays empty.
- Twice per game, you can gather the fans up, shuffle them and deal them again
  in threes.
- After the last redeal, you get the merci (French for "thank you"): once per
  game, you may pull out one covered card and either play it or put it on top
  of its own fan.

### Roed house rules

The new game panel also offers the Roed family's house rules:

- The card left over after seventeen fans of three is put on its foundation,
  and every foundation starts at that rank instead of the ace. If it is a 10,
  each suit runs 10, J, Q, K, A, 2 … 9. The foundations keep that starting rank
  through both redeals.
- In the fans a card goes on the next higher or the next lower card of its
  suit, so 5♣ may go on 4♣ as well as on 6♣. A king and an ace of the same suit
  count as neighbours.
- There is no merci.

A deal number gives the same cards under either rules, and statistics are kept
separately for each.

## Features

- 100,000 numbered deals; each one, with its redeals, is the same every time
- Hints come from a built-in solver, so they lead to a win and not just to a
  legal move. Like a player, it cannot see how a redeal will fall: until the
  last deal it plays the current one out, leaving as many cards home as it
  can, and then suggests the redeal. In the last deal it finds a win if there
  is one, using the merci when the rules allow it.
- Drag cards, or click one to send it to its spot
- Cards that fit their foundation go home by themselves
- Unlimited undo, and restarting the same deal
- Four themes: plum, spruce, midnight and fog
- Six fans across in a wide window, three in a tall one
- Your current game, win streak and best time are saved automatically

## Requirements

- Linux with Wayland or X11, and working OpenGL drivers
- To build: [Rust](https://rustup.rs) 1.95 or newer, and a C compiler for linking
  (such as `gcc`)

Developed and tested on Arch-based Linux (CachyOS) with Hyprland. Other systems
are untested.

## Installation

Clone this repository, then run the installer from its folder:

```sh
./install.sh
```

This builds the game and installs it for the current user:

| File | Location |
|---|---|
| Program | `~/.local/bin/lucie` |
| Launcher entry | `~/.local/share/applications/lucie.desktop` |
| Icon | `~/.local/share/icons/hicolor/scalable/apps/lucie.svg` |

Start it from your app launcher, or run `lucie` if `~/.local/bin` is on your
`PATH`. To uninstall, delete those three files.

To play without installing:

```sh
cargo run --release
```

## Controls

| Key | Action |
|---|---|
| D | Redeal (or click the pile in the top left) |
| Z or U | Undo |
| H | Hint |
| T | Change theme |
| N | Open or close the new game panel |
| Esc | Close the new game panel |

In the new game panel:

| Key | Action |
|---|---|
| 0 to 9 | Type the number of a specific deal |
| Enter | Start that deal, or a random one |
| R | Restart the current deal |
| L | Switch between the standard rules and the Roed house rules |

## Saved data

Your game and statistics are stored in `~/.local/share/lucie/save.json`, or
under `$XDG_DATA_HOME` if it is set. Delete the file to start afresh.

## Development

```sh
cargo test --release
```

| File | Contents |
|---|---|
| `src/game.rs` | The rules, independent of the interface |
| `src/solver.rs` | Search for a winning line, used for hints |
| `src/app.rs` | Layout, animation, input and drawing |
| `src/art.rs` | Card artwork and theme colours |
| `src/store.rs` | Saved games and statistics |

## License

The code and artwork are released under the [MIT License](LICENSE). The bundled
Fira Sans fonts are licensed under the
[SIL Open Font License 1.1](assets/fonts/OFL.txt).
