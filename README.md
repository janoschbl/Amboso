<img src="docs/assets/hero.svg" width="100%" alt="Amboso. Your Forgejo, on the desk and in the pocket. The desktop app and the phone app show the same inbox, half in the dark theme and half in the light one.">

<p align="center">A native Forgejo client for Linux and Android, with your notifications, pull requests and issues.</p>

<p align="center">
<a href="https://github.com/janoschbl/Amboso/releases/latest/download/amboso-linux-x86_64.tar.gz"><img src="docs/assets/download-linux.svg" width="250" alt="Download for Linux"></a>
<a href="https://github.com/janoschbl/Amboso/releases/latest/download/amboso-android.apk"><img src="docs/assets/download-android.svg" width="250" alt="Download for Android"></a>
</p>

<p align="center"><a href="#setup">Setup</a> · <a href="#android-app">Android app</a> · <a href="#features">Features</a> · <a href="#development">Development</a></p>

<p align="center">
<img src="docs/assets/tile-turn.svg" width="49%" alt="Your turn comes first. Whoever waits for you is on top, with the reason.">
<img src="docs/assets/tile-tabs.svg" width="49%" alt="Open where it got interesting. Tabs survive a restart and start at the newest entry.">
<img src="docs/assets/tile-same.svg" width="49%" alt="Repeats hide themselves. The same edit in ten files is read once.">
<img src="docs/assets/tile-agent.svg" width="49%" alt="Hand it to an agent. One click, with the message as the task. It pushes and answers, but never merges.">
<img src="docs/assets/tile-keys.svg" width="49%" alt="Hands on the keyboard. Ctrl K finds anything, Ctrl Tab is the next tab, Ctrl Enter sends the comment.">
<img src="docs/assets/tile-offline.svg" width="49%" alt="There without a network. What you opened before is there at once.">
</p>

### On the desk

<p align="center">
<img src="docs/assets/shots/desk-files.webp" width="49%" alt="The files of a pull request with a line comment inside the diff">
<img src="docs/assets/shots/desk-mention.webp" width="49%" alt="The comment field with a list of people after typing an at sign">
<img src="docs/assets/shots/desk-pulls.webp" width="49%" alt="The list of pull requests: review requested, by you, assigned to you">
<img src="docs/assets/shots/desk-search.webp" width="49%" alt="The search box with two pull requests">
</p>

### In the pocket

<img src="docs/assets/phones.svg" width="100%" alt="Four pages of the phone app: a draft with a button to remove WIP, its diff, a conversation in the light theme, and the list of pull requests">

<img src="docs/assets/notify.svg" width="100%" alt="Notifications without a push service. The phone asks your server itself. From the comment to the notification it took 15 to 34 seconds with the app in the background, 20 seconds in deep sleep and 39 seconds after a restart.">

### Inside

<img src="docs/assets/core.svg" width="100%" alt="One core, two apps. Your Forgejo at the bottom, one Rust core on it, and on top the desktop app drawn with GPUI and the Android app drawn with Jetpack Compose.">

<p align="center"><sub>The real apps with demo data from a local test server. Amboso is Esperanto for anvil, because Forgejo comes from the word for forge.</sub></p>

> [!NOTE]
> Unofficial, not affiliated with Forgejo. It uses your server's Forgejo API with the sign-in of the
> `tea` command line tool, and either can change with a new release.

## Setup

This is the desktop app, which runs on Linux. The phone app has [its own section](#android-app).

### Download

```bash
curl -L https://github.com/janoschbl/Amboso/releases/latest/download/amboso-linux-x86_64.tar.gz | tar xz
amboso/install.sh
```

The script adds Amboso to your app launcher, and the folder can be deleted after that. Do the same again
to update. It needs a 64 bit Intel or AMD computer, a graphics card with Vulkan, and a system from 2022 or
newer, such as Ubuntu 22.04, Debian 12 or Fedora 36.

Then start Amboso, enter your server and sign in through the browser.

### With an agent ![Claude Code](https://img.shields.io/badge/Claude_Code-D97757?logo=claude&logoColor=white) ![Codex](https://img.shields.io/badge/Codex-000000?logo=data%3Aimage%2Fsvg%2Bxml%3Bbase64%2CPHN2ZyBmaWxsPSJ3aGl0ZSIgcm9sZT0iaW1nIiB2aWV3Qm94PSIwIDAgMjQgMjQiIHhtbG5zPSJodHRwOi8vd3d3LnczLm9yZy8yMDAwL3N2ZyI%2BPHRpdGxlPk9wZW5BSTwvdGl0bGU%2BPHBhdGggZD0iTTIyLjI4MTkgOS44MjExYTUuOTg0NyA1Ljk4NDcgMCAwIDAtLjUxNTctNC45MTA4IDYuMDQ2MiA2LjA0NjIgMCAwIDAtNi41MDk4LTIuOUE2LjA2NTEgNi4wNjUxIDAgMCAwIDQuOTgwNyA0LjE4MThhNS45ODQ3IDUuOTg0NyAwIDAgMC0zLjk5NzcgMi45IDYuMDQ2MiA2LjA0NjIgMCAwIDAgLjc0MjcgNy4wOTY2IDUuOTggNS45OCAwIDAgMCAuNTExIDQuOTEwNyA2LjA1MSA2LjA1MSAwIDAgMCA2LjUxNDYgMi45MDAxQTUuOTg0NyA1Ljk4NDcgMCAwIDAgMTMuMjU5OSAyNGE2LjA1NTcgNi4wNTU3IDAgMCAwIDUuNzcxOC00LjIwNTggNS45ODk0IDUuOTg5NCAwIDAgMCAzLjk5NzctMi45MDAxIDYuMDU1NyA2LjA1NTcgMCAwIDAtLjc0NzUtNy4wNzI5em0tOS4wMjIgMTIuNjA4MWE0LjQ3NTUgNC40NzU1IDAgMCAxLTIuODc2NC0xLjA0MDhsLjE0MTktLjA4MDQgNC43NzgzLTIuNzU4MmEuNzk0OC43OTQ4IDAgMCAwIC4zOTI3LS42ODEzdi02LjczNjlsMi4wMiAxLjE2ODZhLjA3MS4wNzEgMCAwIDEgLjAzOC4wNTJ2NS41ODI2YTQuNTA0IDQuNTA0IDAgMCAxLTQuNDk0NSA0LjQ5NDR6bS05LjY2MDctNC4xMjU0YTQuNDcwOCA0LjQ3MDggMCAwIDEtLjUzNDYtMy4wMTM3bC4xNDIuMDg1MiA0Ljc4MyAyLjc1ODJhLjc3MTIuNzcxMiAwIDAgMCAuNzgwNiAwbDUuODQyOC0zLjM2ODV2Mi4zMzI0YS4wODA0LjA4MDQgMCAwIDEtLjAzMzIuMDYxNUw5Ljc0IDE5Ljk1MDJhNC40OTkyIDQuNDk5MiAwIDAgMS02LjE0MDgtMS42NDY0ek0yLjM0MDggNy44OTU2YTQuNDg1IDQuNDg1IDAgMCAxIDIuMzY1NS0xLjk3MjhWMTEuNmEuNzY2NC43NjY0IDAgMCAwIC4zODc5LjY3NjVsNS44MTQ0IDMuMzU0My0yLjAyMDEgMS4xNjg1YS4wNzU3LjA3NTcgMCAwIDEtLjA3MSAwbC00LjgzMDMtMi43ODY1QTQuNTA0IDQuNTA0IDAgMCAxIDIuMzQwOCA3Ljg3MnptMTYuNTk2MyAzLjg1NThMMTMuMTAzOCA4LjM2NCAxNS4xMTkyIDcuMmEuMDc1Ny4wNzU3IDAgMCAxIC4wNzEgMGw0LjgzMDMgMi43OTEzYTQuNDk0NCA0LjQ5NDQgMCAwIDEtLjY3NjUgOC4xMDQydi01LjY3NzJhLjc5Ljc5IDAgMCAwLS40MDctLjY2N3ptMi4wMTA3LTMuMDIzMWwtLjE0Mi0uMDg1Mi00Ljc3MzUtMi43ODE4YS43NzU5Ljc3NTkgMCAwIDAtLjc4NTQgMEw5LjQwOSA5LjIyOTdWNi44OTc0YS4wNjYyLjA2NjIgMCAwIDEgLjAyODQtLjA2MTVsNC44MzAzLTIuNzg2NmE0LjQ5OTIgNC40OTkyIDAgMCAxIDYuNjgwMiA0LjY2ek04LjMwNjUgMTIuODYzbC0yLjAyLTEuMTYzOGEuMDgwNC4wODA0IDAgMCAxLS4wMzgtLjA1NjdWNi4wNzQyYTQuNDk5MiA0LjQ5OTIgMCAwIDEgNy4zNzU3LTMuNDUzN2wtLjE0Mi4wODA1TDguNzA0IDUuNDU5YS43OTQ4Ljc5NDggMCAwIDAtLjM5MjcuNjgxM3ptMS4wOTc2LTIuMzY1NGwyLjYwMi0xLjQ5OTggMi42MDY5IDEuNDk5OHYyLjk5OTRsLTIuNTk3NCAxLjQ5OTctMi42MDY3LTEuNDk5N1oiLz48L3N2Zz4%3D)

```text
Set up Amboso from https://github.com/janoschbl/Amboso
```

### From source

You need git and a recent stable [Rust](https://rustup.rs) (I use 1.99).

```bash
git clone https://github.com/janoschbl/amboso
cd amboso
scripts/install.sh
```

The script makes a release build and adds Amboso to your app launcher. The program stays in this
folder, so don't delete it afterwards. To update, run `git pull` and the script again.

## Android app

The phone app has the same inbox, conversations, diffs, reviews and merges. Its pages are native
Jetpack Compose, and everything below them is the Rust code of the desktop app. It needs Android 9 or
newer.

[Download the APK](https://github.com/janoschbl/Amboso/releases/latest/download/amboso-android.apk) on the phone and open it. Android asks once whether
your browser may install apps. To update, do the same again.

To build it yourself, connect the phone with USB debugging on and run:

```bash
rustup target add aarch64-linux-android
export ANDROID_HOME=~/Android/Sdk   # with NDK 27.1.12297006, and a JDK 21 or newer
scripts/install-android.sh
```

- **Notifications without a push service.** The app asks your server by itself, every minute by default
  and also while it is closed. The settings have the interval and a button to lift Android's battery
  limits, without which checks get delayed when the phone lies still
- **Works without a network.** What was loaded before is there at once
- **Remove WIP** with one tap below the title of a draft, and rename pull requests and issues in the ⋯ menu
- **Hold a message** to quote, copy, edit or delete it, and tap a line of code to comment on it
- **Not there yet:** uploading images, reactions, the T3 Code buttons, and an app for iOS. Videos open in
  the browser

## Features

These are the ones of the desktop app.

<details>
<summary><b>Inbox and notifications</b></summary>

- Pull requests that wait for your answer come first: somebody else had the last word or your review
  is requested, with or without a notification
- "Hide until something new" in the right click menu puts one aside
- Both groups fold away, and read notifications can be shown or hidden
- Mentions of you are highlighted
- Desktop notifications open the exact comment. On Omarchy that also works after the popup is gone
  or the app is closed

</details>

<details>
<summary><b>Pull requests and issues</b></summary>

- Conversation, commits, checks and files with syntax colours
- Pushes, merges and mentions in the history are links. Pull requests and issues open in a tab, at
  the comment that is meant, and commits in the browser
- Changes that repeat an earlier one word for word, or the same rename, are hidden with a link to
  show them. Anything else that needs no review can be hidden by hand. It stays hidden until that
  code changes, and code with an open comment is always shown. The settings (gear at the top) have
  a switch for each of these
- Line comments, approve, request changes, merge, close and reopen
- Rename with the pencil next to the title, and end a draft with "Remove WIP". On the phone both are in
  the menu at the top right, for everybody who may edit the title
- Reviewers with their verdict, assignees and participants next to the conversation
- Lists of your own pull requests, the ones to review and the ones you took part in
- The visible Pulls, Issues or Repos list checks for changes every three seconds. Conversations
  found only through comments are discovered during the slower repository scan.
- Click a screenshot to open it. Scroll to zoom, drag to pan, and double-click to switch between
  fit and 2×. Click outside the image or press Esc to close it.
- Videos show their first frame. Click it, or a link to a video, to play it in the same viewer.
  Space pauses, the arrow keys skip 5 seconds, M mutes. This needs `libmpv`, which comes with
  [mpv](https://mpv.io). Without it a button opens the video in the browser
- `@` in a comment completes people, `@pr123` or `#123` pull requests, `@issue123` issues, and words
  from a title work too

</details>

<details>
<summary><b>Tabs</b></summary>

- Like in a browser: they shrink and survive a restart
- A conversation opens at its newest entry. One you had open before is there at once, and what is
  new follows at the bottom
- New comments, reviews, pushes and checks show up within a few seconds, and at the end of a
  conversation the view follows along
- A repository tab turns into the pull request you open from it

</details>

<details>
<summary><b>Agents (T3 Code)</b></summary>

Buttons on every pull request and issue for [T3 Code](https://github.com/pingdotgg/t3code), also in
the right click and share menus. T3 Code has to run on the same machine.

- **Ask in T3** opens a draft with the link filled in
- **Do in T3** starts an agent right away. It does what the newest comments ask, pushes to the branch
  of the pull request and replies there in your name. It never merges
- On a single message, review or code comment, both are about just that one
- Both use the T3 Code project whose git remote is the repository. "Choose folder for T3 Code" sets
  another one

</details>

<details>
<summary><b>Keyboard</b></summary>

| Keys | Action |
| --- | --- |
| Ctrl K | Search and open |
| Ctrl Tab, Ctrl 1 to 9 | Switch tabs |
| Ctrl W, Ctrl Shift T | Close a tab, bring it back |
| Ctrl R | Refresh |
| Alt 1 to 4 | Inbox, pulls, issues, repositories |
| F6, Shift F6 | Next or previous part of the window |
| Tab, arrow keys | Next control, next row or line of code |
| Shift F10 | Menu of the right mouse button |
| Ctrl Enter | Send a comment |
| Ctrl , | Settings |

</details>

<details>
<summary><b>Sign-in</b></summary>

- OAuth with PKCE and the client id that every Forgejo ships for `tea`, so the consent page says
  "tea" and nobody has to register an application
- An access token works if a server has that application disabled
- Several accounts, on one server or on many: a click on your picture at the top right switches
  between them or adds one. Each keeps its own tabs and inbox
- The login is kept in the system keyring, or in a file only you can read if there is no keyring
- Conversations you opened and those in your lists are kept in `~/.local/share/amboso`, in files only
  you can read. Signing out deletes those of that account

</details>

<details>
<summary><b>App</b></summary>

- Native Rust and GPUI, one window per user
- Dark or light, English or German
- Drag the edge of the list to resize it, double click to reset

</details>

## Limits

- On the desktop, notifications arrive only while the app is running. It asks the server every 30 seconds.
- Only the open account is asked. What happened on the others is announced when you switch to them.
- It does not create issues and pull requests. "Open in browser" in the share menu leads to the page that
  does.

## Development

```bash
cargo run
cargo test --workspace
```

- `crates/core` is what both apps share: the API, signing in, diffs and Markdown
- `crates/mobile` answers the phone app in JSON, `android` is the app itself.
  `cargo run -p amboso-mobile --example ask -- <server> <token> inbox '{}'` asks it without a phone

<details>
<summary><b>Test instance and scripts</b></summary>

- `AMBOSO_CONFIG_DIR=<path>` starts a separate instance with its own login
- `AMBOSO_DIFF_REPO=<path> cargo test agrees_with` checks the diff parser against the history of
  another repository
- `AMBOSO_VIDEOS=<folder> cargo test these_files -- --nocapture` plays every file in a folder and
  prints how that went. With `AMBOSO_FUZZ=<seconds>`, `damaged_files` does it with broken copies
- `scripts/seed.py` fills an empty test server
- A tag like `v0.1.0` builds the Linux download on GitHub. `scripts/package-android.sh` builds the APK, which
  needs the key of the published app
- `uv run --with fonttools docs/assets/make.py` draws the pictures of this page again

</details>

## Credits

Amboso is based on [Rusty Teams](https://github.com/danieldaeschle/rusty-teams) by Daniel Däschle, a
native Teams client that is well worth a look.

Icons are [Octicons](https://github.com/primer/octicons) (MIT). Fonts are Google Sans Flex and
JetBrains Mono (SIL Open Font License). The licence texts are next to the files in `assets`.

## Licence

[MIT](LICENSE)
