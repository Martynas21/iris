# Iris

A TV interface for a second display. Iris opens a browser with a home page for the TV, and turns
your phone into its remote control: open apps, browse and search them, control the video, or move
the pointer with a touchpad. The button in the corner of the remote hides the browser around the page.

YouTube and Netflix are understood best. Any other site can be used with the touchpad: tap a field to
type into it with the phone's keyboard, or a dropdown to choose from it on the phone. Closing the
touchpad lists whatever can be clicked on the screen. Search uses Google there, and also opens
addresses. Passwords have to be typed on the computer, because the phone's connection isn't encrypted.

Apps stay open in tabs of their own, so switching between them is instant and each is as you left it.
Leaving an app pauses its video. The first five in `iris.toml` load behind the home page when Iris
starts, and the others when they're first opened.

Videos play their sound on the TV when it's connected over HDMI, whatever the Mac's own sound output is.

A TV with Google Cast on the same Wi-Fi works without a cable: choose it with the button next to the one for
full screen. Pictures and sound are a fraction of a second late, and so is the pointer. If they stutter, the
Wi-Fi is too slow for it, and a cable works better.

Iris runs on macOS, with Chrome, Brave, Edge, Opera, Opera GX, Vivaldi or Chromium.

## Use

```sh
cargo install --path .
iris run    # in this folder, where iris.toml is
```

Iris asks which browser to use and remembers the answer. Then scan the code on the TV with a phone
on the same Wi-Fi. On the computer itself, the remote is at <http://localhost:7777/rc>.

While Iris runs, `iris open <tile>`, `iris play-pause` and `iris pair` control it from a terminal.

The settings are in `iris.toml` in the current folder. `--config` picks another file.

| Setting       | Meaning                                                              |
| ------------- | -------------------------------------------------------------------- |
| `server_port` | The port for the TV's home page and the remote                       |
| `debug_port`  | The port through which Iris controls the browser                     |
| `tiles`       | The apps on the home page, each with a `name` and a `url`            |
| `theme`       | The landscape on the home page: `"hills"` (default) or `"sea"`       |
| `browser`     | The browser to use, instead of asking                                |
| `profile_dir` | Where browser profiles and paired phones are kept, instead of in `~/Library/Application Support/Iris/profiles` |

## How it works

```text
phone ──HTTP──▶ server ──▶ browser::Session ──DevTools──▶ TV tabs
                  │                                          │
                  └── access: this computer or a paired phone└── scripts/page.js: reads and controls the page
```

- `src/server` serves the pages in `templates` and `static`, and decides who may do what.
- `src/browser` drives the TV's tabs through the Chrome DevTools Protocol, one for the home page and
  at least one for each app. `quiet.js` keeps those that aren't on the TV silent. `scripts` holds what runs
  inside the page: `page.js` carries out an action, `youtube.js`, `youtube_music.js`, `netflix.js` and `google.js` know
  their sites, `screen.js` lists what can be clicked anywhere else, and `fields.js` finds what can be
  typed into or chosen from.
- `src/browser/cast.rs` shows the current tab on a TV over the network, through the browser's own
  support for Google Cast. That part of the DevTools Protocol is experimental.
- `src/protocol.rs` is the JSON between the phone and the server.

The browser's debugging port is open to other programs on the same computer while Iris runs, so its
profile is separate from your usual one.

## Develop

```sh
cargo test                        # includes the server against a fake browser
node --test "tests/*.test.mjs"    # the pages and scripts, in headless Chrome
node tests/tv_home.mjs [folder]   # how the TV home page looks through the day, with screenshots
```

The browser tests need Node 22 or later and Google Chrome. Set `CHROME` if it isn't in
`/Applications`.
